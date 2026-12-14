"""Layouts & sharing modal dialog for PadRelay for Linux.

Supports:
- Importing and exporting clean Linux PadRelay `.conf` profiles
- Safe importing of Steam Input `controller_mappings` `.vdf` files
- Bidirectional conversion with Windows PadRelay `padrelay-layout-1` `.json` files
  with full parity across all newly supported Linux actions, chords, modes, and axes
- Explicit limitation reporting and user confirmation before any lossy conversion
- Local personal named `.conf` presets under `$XDG_CONFIG_HOME/padrelay/layouts`

Privacy & safety invariants:
- Never imports or exports personal executable paths, aliases, `# Profile path:`
  comments, raw embedded Steam VDF blobs, or attached custom audio/sounds.
- Never writes to or overwrites the live PadRelay config (`profile.conf`),
  game profiles (`games/`), or local backups (`backups/`); returning a `.conf`
  draft from `choose_layout()` hands it back to the caller.
- All file operations are local, regular-file checked, and strictly size-bounded.
"""

from __future__ import annotations

import copy
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import re
import stat
import tempfile
from typing import Any, Callable, Dict, List, Optional, Sequence, Tuple
import unicodedata

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gtk, Pango  # noqa: E402


# ---------------------------------------------------------------------------
# Constants & protocol tables (aligned with linux/src/{controls,profile}.cpp
# and standalone/{controls,layout,profiles,steam_layout,share_windows}.go)
# ---------------------------------------------------------------------------

MAX_CONF_BYTES = 512 * 1024          # 512 KiB (matches kMaxProfileBytes)
MAX_VDF_BYTES = 4 * 1024 * 1024      # 4 MiB (matches maxVDF)
MAX_JSON_BYTES = 8 * 1024 * 1024     # 8 MiB (matches 2 * maxVDF)
MAX_ACTION_SETS = 8                  # matches kMaxActionSets
MAX_PRESETS = 256
MAX_LIMITATIONS = 80
MAX_LAYOUT_ROWS = 4096
MAX_JSON_OBJECTS = MAX_LAYOUT_ROWS * 3
MAX_JSON_DEPTH = 32

MAX_VDF_TOKENS = 160_000
MAX_VDF_DEPTH = 48
MAX_STEAM_PRESETS = 64
MAX_STEAM_INPUT_USES = 5000

MIN_RAPID_RATE = 1
MAX_RAPID_RATE = 25
DEFAULT_RAPID_RATE = 10

MIN_DELAY_MS = 50
MAX_DELAY_MS = 3000
DEFAULT_DELAY_MS = 250

MAX_HOLD_MS = 3000

WINDOWS_LAYOUT_FORMAT = "padrelay-layout-1"

# Full 48 button sources (original 34 + 14 soft-pull, cap-sense touch, and stick directional sources)
BUTTON_SOURCES: Tuple[Tuple[str, str, bool], ...] = (
    ("a", "A", False),
    ("b", "B", False),
    ("x", "X", False),
    ("y", "Y", False),
    ("lb", "Left bumper", False),
    ("rb", "Right bumper", False),
    ("ls", "Left stick click", False),
    ("rs", "Right stick click", False),
    ("back", "View", False),
    ("start", "Menu", False),
    ("guide", "Steam button", False),
    ("up", "D-pad up", False),
    ("down", "D-pad down", False),
    ("left", "D-pad left", False),
    ("right", "D-pad right", False),
    ("r4", "R4 (upper right)", False),
    ("l4", "L4 (upper left)", False),
    ("r5", "R5 (lower right)", False),
    ("l5", "L5 (lower left)", False),
    ("quick", "Quick access", False),
    ("rpad-click", "Right pad click", False),
    ("lpad-click", "Left pad click", False),
    ("lt", "L2 full pull", True),
    ("rt", "R2 full pull", True),
    ("lpad-touch", "Left pad touch", True),
    ("rpad-touch", "Right pad touch", True),
    ("lpad-up", "Left pad D-pad up", True),
    ("lpad-down", "Left pad D-pad down", True),
    ("lpad-left", "Left pad D-pad left", True),
    ("lpad-right", "Left pad D-pad right", True),
    ("rpad-up", "Right pad D-pad up", True),
    ("rpad-down", "Right pad D-pad down", True),
    ("rpad-left", "Right pad D-pad left", True),
    ("rpad-right", "Right pad D-pad right", True),
    ("lt-soft", "L2 soft pull", True),
    ("rt-soft", "R2 soft pull", True),
    ("ls-touch", "Left stick touch", True),
    ("rs-touch", "Right stick touch", True),
    ("lg-touch", "Left grip touch", True),
    ("rg-touch", "Right grip touch", True),
    ("ls-up", "Left stick up", True),
    ("ls-down", "Left stick down", True),
    ("ls-left", "Left stick left", True),
    ("ls-right", "Left stick right", True),
    ("rs-up", "Right stick up", True),
    ("rs-down", "Right stick down", True),
    ("rs-left", "Right stick left", True),
    ("rs-right", "Right stick right", True),
)

BUTTON_SOURCE_ORDER: Tuple[str, ...] = tuple(s[0] for s in BUTTON_SOURCES)
BUTTON_SOURCE_LABELS: Dict[str, str] = {s[0]: s[1] for s in BUTTON_SOURCES}
BUTTON_SOURCE_SET = frozenset(BUTTON_SOURCE_ORDER)

BUTTON_SOURCE_ALIASES: Dict[str, str] = {
    "view": "back",
    "menu": "start",
    "steam": "guide",
    "qam": "quick",
}

# Retained as empty map for API compatibility: all 48 Windows sources are now supported on Linux.
WINDOWS_ONLY_SOURCES: Dict[str, str] = {}
ALL_WINDOWS_SOURCES = BUTTON_SOURCE_SET

# Sources allowed by Windows `canActivate` (standalone/profiles.go)
WINDOWS_CAN_ACTIVATE_LINUX = frozenset(
    sid for sid, _, synth in BUTTON_SOURCES
    if (not synth) or sid in ("lt", "rt", "lt-soft", "rt-soft") or sid.endswith("-touch")
)

XBOX_OUTPUTS: Tuple[Tuple[str, str], ...] = (
    ("none", "Unassigned"),
    ("a", "Xbox A"),
    ("b", "Xbox B"),
    ("x", "Xbox X"),
    ("y", "Xbox Y"),
    ("lb", "Xbox LB"),
    ("rb", "Xbox RB"),
    ("ls", "Xbox Left Stick Click"),
    ("rs", "Xbox Right Stick Click"),
    ("back", "Xbox Back"),
    ("start", "Xbox Start"),
    ("guide", "Xbox Guide"),
    ("up", "Xbox D-pad Up"),
    ("down", "Xbox D-pad Down"),
    ("left", "Xbox D-pad Left"),
    ("right", "Xbox D-pad Right"),
    ("lt", "Xbox LT (full pull)"),
    ("rt", "Xbox RT (full pull)"),
)

XBOX_OUTPUT_LABELS: Dict[str, str] = dict(XBOX_OUTPUTS)
XBOX_OUTPUT_SET = frozenset(XBOX_OUTPUT_LABELS)

DESKTOP_ACTIONS: Dict[str, str] = {
    "mouse-left": "Mouse left button",
    "mouse-right": "Mouse right button",
    "mouse-middle": "Mouse middle button",
    "mouse-back": "Mouse back button",
    "mouse-forward": "Mouse forward button",
    "wheel-up": "Mouse wheel up",
    "wheel-down": "Mouse wheel down",
    "open-editor": "Open PadRelay editor",
}

_CANONICAL_KEY_NAMES: Dict[int, str] = {
    0x20: "Space", 0x0D: "Enter", 0x1B: "Escape", 0x09: "Tab", 0x08: "Backspace",
    0xA0: "Left Shift", 0xA1: "Right Shift", 0xA2: "Left Ctrl", 0xA3: "Right Ctrl",
    0xA4: "Left Alt", 0xA5: "Right Alt", 0x26: "Up", 0x28: "Down", 0x25: "Left",
    0x27: "Right", 0x2D: "Insert", 0x2E: "Delete", 0x24: "Home", 0x23: "End",
    0x21: "Page Up", 0x22: "Page Down", 20: "Caps Lock", 19: "Pause",
    144: "Num Lock", 145: "Scroll Lock", 93: "Menu", 186: ";", 187: "=",
    188: ",", 189: "-", 190: ".", 191: "/", 192: "Grave", 219: "[",
    220: "\\", 221: "]", 222: "'",
}
for _c in range(ord("A"), ord("Z") + 1):
    _CANONICAL_KEY_NAMES[_c] = chr(_c)
for _d in range(ord("0"), ord("9") + 1):
    _CANONICAL_KEY_NAMES[_d] = chr(_d)
for _fi in range(1, 25):
    _CANONICAL_KEY_NAMES[0x6F + _fi] = f"F{_fi}"
for _ni, _nname in enumerate((
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9",
    "*", "+", "Separator", "-", ".", "/",
)):
    _CANONICAL_KEY_NAMES[96 + _ni] = f"Numpad {_nname}"

for _vk, _kname in _CANONICAL_KEY_NAMES.items():
    DESKTOP_ACTIONS[f"key-{_vk}"] = f"Keyboard {_kname}"

# Backward-compatible alias name
WINDOWS_DESKTOP_ACTIONS = DESKTOP_ACTIONS

ALL_OUTPUT_LABELS: Dict[str, str] = {**XBOX_OUTPUT_LABELS, **DESKTOP_ACTIONS}
ALL_OUTPUT_SET = frozenset(ALL_OUTPUT_LABELS)

OUTPUT_ALIASES: Dict[str, str] = {
    "": "none",
    "off": "none",
    "unassigned": "none",
    "view": "back",
    "menu": "start",
}

# Lookup from lowercase `"keyboard <name>"` -> `"key-<vk>"` for Steam VDF `key_press`
_STEAM_KEY_LOOKUP: Dict[str, str] = {
    f"keyboard {_kname}".lower(): f"key-{_vk}"
    for _vk, _kname in _CANONICAL_KEY_NAMES.items()
}

RAPID_BUTTON_MODES = frozenset({"rapid", "rapid-toggle"})
TIMED_BUTTON_MODES = frozenset({"tap", "long", "double"})
EDGE_BUTTON_MODES = frozenset({"press", "release", "press-release"})

LINUX_BUTTON_MODES = frozenset({
    "held", "toggle", "rapid", "rapid-toggle",
    "tap", "long", "double", "press", "release", "press-release",
})

WINDOWS_BUTTON_MODES = frozenset({
    "held", "toggle", "rapid-held", "rapid-toggle",
    "tap", "long", "double", "press", "release", "press-release",
})

AXIS_SOURCES: Tuple[Tuple[str, str], ...] = (
    ("left-stick", "Left stick"),
    ("right-stick", "Right stick"),
    ("left-trigger", "Left trigger"),
    ("right-trigger", "Right trigger"),
    ("left-pad", "Left trackpad"),
    ("right-pad", "Right trackpad"),
    ("gyro", "Gyro"),
)

AXIS_SOURCE_ORDER: Tuple[str, ...] = tuple(a[0] for a in AXIS_SOURCES)
AXIS_SOURCE_LABELS: Dict[str, str] = dict(AXIS_SOURCES)
AXIS_SOURCE_SET = frozenset(AXIS_SOURCE_ORDER)

AXIS_ALLOWED_TARGETS: Dict[str, frozenset] = {
    "left-stick": frozenset({"off", "left-stick", "right-stick", "d-pad", "mouse"}),
    "right-stick": frozenset({"off", "left-stick", "right-stick", "d-pad", "mouse"}),
    "left-trigger": frozenset({"off", "left-trigger", "right-trigger"}),
    "right-trigger": frozenset({"off", "left-trigger", "right-trigger"}),
    "left-pad": frozenset({"off", "left-stick", "right-stick", "d-pad", "click-d-pad", "mouse"}),
    "right-pad": frozenset({"off", "left-stick", "right-stick", "d-pad", "click-d-pad", "mouse"}),
    "gyro": frozenset({"off", "left-stick", "right-stick", "mouse"}),
}

WINDOWS_AXIS_ALLOWED_TARGETS = AXIS_ALLOWED_TARGETS

AXIS_TARGET_LABELS: Dict[str, str] = {
    "off": "Off",
    "left-stick": "Left stick",
    "right-stick": "Right stick",
    "left-trigger": "Left trigger",
    "right-trigger": "Right trigger",
    "d-pad": "D-pad (touch)",
    "click-d-pad": "D-pad (click)",
    "mouse": "Mouse",
}

RESPONSE_CURVES = frozenset({"linear", "precision", "aggressive"})

_STEAM_BUTTONS: Dict[str, str] = {
    "button_a": "a",
    "button_b": "b",
    "button_x": "x",
    "button_y": "y",
    "button_back_left": "l4",
    "button_back_right": "r4",
    "button_menu": "back",
    "button_escape": "start",
    "left_bumper": "lb",
    "right_bumper": "rb",
    "button_back_left_upper": "l4",
    "button_back_right_upper": "r4",
    "button_back_left_lower": "l5",
    "button_back_right_lower": "r5",
    "dpad_north": "up",
    "dpad_south": "down",
    "dpad_east": "right",
    "dpad_west": "left",
}

_STEAM_AXIS_GROUPS: Dict[str, Tuple[str, str]] = {
    "joystick": ("left-stick", "ls"),
    "right_joystick": ("right-stick", "rs"),
    "left_trigger": ("left-trigger", "lt"),
    "right_trigger": ("right-trigger", "rt"),
    "left_trackpad": ("left-pad", "lpad"),
    "right_trackpad": ("right-pad", "rpad"),
    "gyro": ("gyro", ""),
}


# ---------------------------------------------------------------------------
# Exceptions & data models
# ---------------------------------------------------------------------------

class LayoutError(ValueError):
    """Raised when a layout file is invalid, unsafe, or cannot be read/written."""


@dataclass
class ButtonBinding:
    output: str = "none"
    mode: str = "held"
    rate_hz: int = DEFAULT_RAPID_RATE
    also: str = ""
    delay_ms: int = 0

    def sanitize(self) -> None:
        out_parsed = parse_output_action(self.output)
        self.output = out_parsed if out_parsed is not None else "none"
        if self.output == "none":
            self.also = ""
            self.mode = "held"
            self.rate_hz = DEFAULT_RAPID_RATE
            self.delay_ms = 0
            return

        also_parsed = parse_output_action(self.also) if self.also else "none"
        if (
            also_parsed is None
            or also_parsed == "none"
            or also_parsed == self.output
            or also_parsed == "open-editor"
            or self.output == "open-editor"
        ):
            self.also = ""
        else:
            self.also = also_parsed

        if self.output == "open-editor":
            self.mode = "held"
            self.rate_hz = DEFAULT_RAPID_RATE
            self.delay_ms = 0
            return

        if self.mode == "rapid-held":
            self.mode = "rapid"
        if self.mode not in LINUX_BUTTON_MODES:
            self.mode = "held"

        if self.mode in RAPID_BUTTON_MODES:
            self.rate_hz = max(MIN_RAPID_RATE, min(MAX_RAPID_RATE, int(self.rate_hz)))
            self.delay_ms = 0
        elif self.mode in TIMED_BUTTON_MODES:
            self.rate_hz = DEFAULT_RAPID_RATE
            d = int(self.delay_ms)
            self.delay_ms = 0 if d <= 0 else max(MIN_DELAY_MS, min(MAX_DELAY_MS, d))
        else:
            self.rate_hz = DEFAULT_RAPID_RATE
            self.delay_ms = 0

    def format_conf(self) -> str:
        if self.output == "none":
            return "none"
        head = f"{self.output}+{self.also}" if self.also else self.output
        if self.mode == "held":
            return head
        if self.mode in RAPID_BUTTON_MODES:
            return f"{head},{self.mode},{self.rate_hz}"
        if self.mode in TIMED_BUTTON_MODES:
            if self.delay_ms > 0:
                return f"{head},{self.mode},{self.delay_ms}"
            return f"{head},{self.mode}"
        return f"{head},{self.mode}"

    def describe(self) -> str:
        if self.output == "none":
            return "Unassigned"
        out = ALL_OUTPUT_LABELS.get(self.output, self.output)
        if self.also:
            out += " + " + ALL_OUTPUT_LABELS.get(self.also, self.also)
        if self.mode == "toggle":
            return f"{out}  ·  Toggle"
        if self.mode == "rapid":
            return f"{out}  ·  Rapid ({self.rate_hz} Hz)"
        if self.mode == "rapid-toggle":
            return f"{out}  ·  Rapid toggle ({self.rate_hz} Hz)"
        if self.mode in TIMED_BUTTON_MODES:
            ms = self.delay_ms if self.delay_ms > 0 else DEFAULT_DELAY_MS
            labels = {"tap": "Tap", "long": "Long press", "double": "Double press"}
            return f"{out}  ·  {labels[self.mode]} ({ms} ms)"
        if self.mode == "press":
            return f"{out}  ·  Once on press"
        if self.mode == "release":
            return f"{out}  ·  Once on release"
        if self.mode == "press-release":
            return f"{out}  ·  Once on press & release"
        return out


@dataclass
class AxisConfig:
    target: str = "off"
    deadzone: int = 10
    sensitivity: int = 100
    curve: str = "linear"
    invert_x: bool = False
    invert_y: bool = False
    threshold: int = 60
    activation: str = ""
    soft_threshold: int = 0

    def sanitize(self, source: str) -> None:
        allowed = AXIS_ALLOWED_TARGETS.get(source, frozenset({"off"}))
        if self.target not in allowed:
            self.target = "off"
        self.deadzone = max(0, min(95, int(self.deadzone)))
        self.sensitivity = max(1, min(300, int(self.sensitivity)))
        if self.curve not in RESPONSE_CURVES:
            self.curve = "linear"
        self.invert_x = bool(self.invert_x)
        self.invert_y = bool(self.invert_y)
        self.threshold = max(1, min(100, int(self.threshold)))
        if source in ("left-trigger", "right-trigger"):
            self.soft_threshold = max(0, min(99, int(self.soft_threshold)))
            if self.soft_threshold >= self.threshold:
                self.soft_threshold = max(0, self.threshold - 1)
        else:
            self.soft_threshold = 0
        act = self.activation.strip().lower()
        if act in ("", "always"):
            self.activation = act
        else:
            parsed = parse_button_source(act)
            self.activation = parsed if parsed is not None else ""


@dataclass
class ActionSet:
    name: str = "shift"
    trigger: str = "l5"
    toggle: bool = False
    buttons: Dict[str, ButtonBinding] = field(default_factory=dict)
    axes: Dict[str, AxisConfig] = field(default_factory=dict)
    second: str = ""
    hold_ms: int = 0


@dataclass
class LinuxProfile:
    name: str = "default"
    rumble_scale: int = 100
    buttons: Dict[str, ButtonBinding] = field(default_factory=dict)
    axes: Dict[str, AxisConfig] = field(default_factory=dict)
    sets: List[ActionSet] = field(default_factory=list)

    @classmethod
    def defaults(cls) -> "LinuxProfile":
        buttons: Dict[str, ButtonBinding] = {}
        for sid in BUTTON_SOURCE_ORDER:
            if sid in (
                "a", "b", "x", "y", "lb", "rb", "ls", "rs",
                "back", "start", "guide", "up", "down", "left", "right",
            ):
                buttons[sid] = ButtonBinding(output=sid)
            elif sid.startswith(("lpad-", "rpad-", "ls-", "rs-")) and sid.split("-", 1)[1] in ("up", "down", "left", "right"):
                buttons[sid] = ButtonBinding(output=sid.split("-", 1)[1])
            else:
                buttons[sid] = ButtonBinding(output="none")

        axes = {sid: default_axis_for(sid) for sid in AXIS_SOURCE_ORDER}
        return cls(name="default", rumble_scale=100, buttons=buttons, axes=axes, sets=[])

    def clone(self) -> "LinuxProfile":
        return copy.deepcopy(self)

    def sanitize(self) -> None:
        self.name = sanitize_profile_name(self.name, fallback="default")
        self.rumble_scale = max(0, min(100, int(self.rumble_scale)))

        default_p = LinuxProfile.defaults()
        clean_buttons: Dict[str, ButtonBinding] = {}
        for sid in BUTTON_SOURCE_ORDER:
            b = self.buttons.get(sid, default_p.buttons[sid])
            b = copy.copy(b)
            b.sanitize()
            clean_buttons[sid] = b
        self.buttons = clean_buttons

        clean_axes: Dict[str, AxisConfig] = {}
        for sid in AXIS_SOURCE_ORDER:
            a = self.axes.get(sid, default_p.axes[sid])
            a = copy.copy(a)
            a.sanitize(sid)
            clean_axes[sid] = a
        self.axes = clean_axes

        self.sets = self.sets[:MAX_ACTION_SETS]
        used_names: set[str] = set()
        for s in self.sets:
            s.name = sanitize_conf_set_name(s.name, used_names)
            if s.trigger not in WINDOWS_CAN_ACTIVATE_LINUX:
                s.trigger = "l5"
            sec = parse_button_source(s.second) if s.second else None
            s.second = sec if (sec is not None and sec in WINDOWS_CAN_ACTIVATE_LINUX and sec != s.trigger) else ""
            s.toggle = bool(s.toggle)
            s.hold_ms = max(0, min(MAX_HOLD_MS, int(s.hold_ms)))
            s.buttons = {
                k: _sanitized_binding(v)
                for k, v in s.buttons.items()
                if k in BUTTON_SOURCE_SET
            }
            s.axes = {
                k: _sanitized_axis(k, v)
                for k, v in s.axes.items()
                if k in AXIS_SOURCE_SET
            }


def _sanitized_binding(b: ButtonBinding) -> ButtonBinding:
    out = copy.copy(b)
    out.sanitize()
    return out


def _sanitized_axis(src: str, a: AxisConfig) -> AxisConfig:
    out = copy.copy(a)
    out.sanitize(src)
    return out


def default_axis_for(source: str) -> AxisConfig:
    """Matches default_axis_for() in linux/src/profile.cpp."""
    if source == "left-stick":
        return AxisConfig(target="left-stick", deadzone=10, sensitivity=100, curve="linear", threshold=60)
    if source == "right-stick":
        return AxisConfig(target="right-stick", deadzone=10, sensitivity=100, curve="linear", threshold=60)
    if source == "left-trigger":
        return AxisConfig(target="left-trigger", deadzone=5, sensitivity=100, curve="linear", threshold=65)
    if source == "right-trigger":
        return AxisConfig(target="right-trigger", deadzone=5, sensitivity=100, curve="linear", threshold=65)
    if source in ("left-pad", "right-pad"):
        return AxisConfig(target="off", deadzone=20, sensitivity=100, curve="linear", threshold=35)
    if source == "gyro":
        return AxisConfig(target="off", deadzone=0, sensitivity=100, curve="linear", threshold=60, activation="lt")
    return AxisConfig(target="off")


def windows_default_axis_for(source: str) -> AxisConfig:
    """Matches profile.axis() defaults in standalone/profiles.go."""
    default_target = {
        "left-stick": "left-stick",
        "right-stick": "right-stick",
        "left-trigger": "left-trigger",
        "right-trigger": "right-trigger",
        "left-pad": "off",
        "right-pad": "off",
        "gyro": "off",
    }[source]
    dz = 18 if source in ("left-pad", "right-pad") else (4 if source == "gyro" else 0)
    return AxisConfig(
        target=default_target,
        deadzone=dz,
        sensitivity=100,
        curve="linear",
        invert_x=False,
        invert_y=False,
        threshold=70,
        activation="",
        soft_threshold=0,
    )


@dataclass
class ConversionResult:
    profile: LinuxProfile
    title: str
    source_format: str   # "linux-conf" | "windows-json" | "steam-vdf" | "preset" | "current" | "defaults"
    limitations: List[str] = field(default_factory=list)
    source_notes: List[str] = field(default_factory=list)

    @property
    def is_lossy(self) -> bool:
        return bool(self.limitations)


@dataclass
class JsonExportResult:
    payload: Dict[str, Any]
    text: str
    limitations: List[str] = field(default_factory=list)

    @property
    def is_lossy(self) -> bool:
        return bool(self.limitations)


@dataclass
class PresetEntry:
    name: str
    path: Path
    profile: Optional[LinuxProfile] = None
    error: Optional[str] = None


# ---------------------------------------------------------------------------
# String & label validation / sanitization
# ---------------------------------------------------------------------------

def _is_forbidden_label_char(ch: str) -> bool:
    code = ord(ch)
    if code < 0x20 or code == 0x7F:
        return True
    if 0x2028 <= code <= 0x202E or 0x2066 <= code <= 0x2069:
        return True
    return unicodedata.category(ch) == "Cc"


def is_safe_label(text: str, max_len: int = 128) -> bool:
    """Matches standalone/layout.go layoutLabel()."""
    if not isinstance(text, str) or len(text) > max_len:
        return False
    return not any(_is_forbidden_label_char(ch) for ch in text)


def steam_label(raw: str, fallback: str) -> str:
    """Matches standalone/steam_layout.go steamLabel(): keeps up to 128 safe runes."""
    if not isinstance(raw, str):
        return fallback
    chars: List[str] = []
    for ch in raw.strip():
        if len(chars) == 128:
            break
        chars.append(" " if _is_forbidden_label_char(ch) else ch)
    clean = "".join(chars).strip()
    return clean if clean else fallback


def sanitize_profile_name(raw: str, fallback: str = "default", max_len: int = 64) -> str:
    """Sanitize a profile display name for Linux `.conf` `[general] name = ...`.

    Also strips `#` and `;` because C++ `parse_profile_text()` treats them as
    inline comment delimiters.
    """
    if not isinstance(raw, str):
        return fallback
    cleaned_chars = []
    for ch in raw.strip():
        if _is_forbidden_label_char(ch) or ch in "#;":
            cleaned_chars.append(" ")
        else:
            cleaned_chars.append(ch)
    cleaned = re.sub(r"\s+", " ", "".join(cleaned_chars)).strip()
    if len(cleaned) > max_len:
        cleaned = cleaned[:max_len].strip()
    return cleaned or fallback


def sanitize_conf_set_name(raw: str, used: set[str]) -> str:
    """Sanitize an action-set name so `[set.<name>]` parses identically in C++."""
    lowered = (raw or "").strip().lower()
    lowered = lowered.replace(".axis.", "-")
    slug = re.sub(r"[^a-z0-9_-]+", "-", lowered).strip("-_")
    if not slug:
        slug = "shift"
    slug = slug[:40].strip("-_") or "shift"
    candidate = slug
    suffix = 2
    while candidate in used:
        candidate = f"{slug[:36]}-{suffix}"
        suffix += 1
    used.add(candidate)
    return candidate


def safe_export_filename(title: str, ext: str) -> str:
    """Build a safe default local filename stem without leaking paths."""
    cleaned = sanitize_profile_name(title, fallback="", max_len=64)
    cleaned = re.sub(r'[\\/:*?"<>|]+', "", cleaned).strip(". ")
    if not cleaned or cleaned.upper() in ("CON", "PRN", "AUX", "NUL"):
        cleaned = "padrelay-layout"
    return f"{cleaned}{ext}"


def _add_limitation(items: List[str], message: str) -> None:
    msg = re.sub(r"\s+", " ", message).strip()
    if not msg:
        return
    if len(msg) > 220:
        msg = msg[:210] + "…"
    if msg in items:
        return
    if len(items) < MAX_LIMITATIONS:
        items.append(msg)
    elif len(items) == MAX_LIMITATIONS:
        items.append("Additional unsupported settings omitted.")


# ---------------------------------------------------------------------------
# Token parsers aligned with linux/src/controls.cpp & standalone/controls.go
# ---------------------------------------------------------------------------

def parse_button_source(raw: str) -> Optional[str]:
    lower = raw.strip().lower()
    lower = BUTTON_SOURCE_ALIASES.get(lower, lower)
    return lower if lower in BUTTON_SOURCE_SET else None


def parse_xbox_output(raw: str) -> Optional[str]:
    lower = raw.strip().lower()
    lower = OUTPUT_ALIASES.get(lower, lower)
    return lower if lower in XBOX_OUTPUT_SET else None


def parse_output_action(raw: str) -> Optional[str]:
    """Parse any canonical PadRelay output action (`none`, Xbox, mouse, wheel, `key-<vk>`, `open-editor`)."""
    lower = raw.strip().lower()
    lower = OUTPUT_ALIASES.get(lower, lower)
    return lower if lower in ALL_OUTPUT_SET else None


def parse_button_mode_conf(raw: str) -> Optional[str]:
    lower = raw.strip().lower()
    if lower in ("held", "hold", "normal"):
        return "held"
    if lower == "toggle":
        return "toggle"
    if lower in ("rapid", "rapid-held", "turbo"):
        return "rapid"
    if lower == "rapid-toggle":
        return "rapid-toggle"
    if lower == "tap":
        return "tap"
    if lower in ("long", "long-press"):
        return "long"
    if lower in ("double", "double-press"):
        return "double"
    if lower in ("press", "start"):
        return "press"
    if lower == "release":
        return "release"
    if lower in ("press-release", "edges"):
        return "press-release"
    return None


def parse_axis_target(raw: str) -> Optional[str]:
    lower = raw.strip().lower()
    if lower in ("off", "none"):
        return "off"
    if lower in ("left-stick", "right-stick", "left-trigger", "right-trigger", "mouse"):
        return lower
    if lower in ("d-pad", "dpad"):
        return "d-pad"
    if lower in ("click-d-pad", "click-dpad"):
        return "click-d-pad"
    return None


def parse_response_curve(raw: str) -> Optional[str]:
    lower = raw.strip().lower()
    return lower if lower in RESPONSE_CURVES else None


def _parse_int_strict(raw: str) -> Optional[int]:
    s = raw.strip()
    if not s:
        return None
    if not re.fullmatch(r"[+-]?\d{1,7}", s):
        return None
    val = int(s)
    if abs(val) > 1_000_000:
        return None
    return val


def _parse_bool_strict(raw: str) -> Optional[bool]:
    lower = raw.strip().lower()
    if lower in ("true", "1", "on", "yes"):
        return True
    if lower in ("false", "0", "off", "no"):
        return False
    return None


def _is_strict_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool)


# ---------------------------------------------------------------------------
# Linux .conf parser & serializer (aligned with core agent profile.cpp contract)
# ---------------------------------------------------------------------------

def _parse_conf_binding(value: str) -> ButtonBinding:
    parts = [p.strip() for p in value.split(",")]
    if not parts:
        raise LayoutError(f"invalid button binding '{value}'")

    head = parts[0]
    if "+" in head:
        chord_parts = [p.strip() for p in head.split("+")]
        if len(chord_parts) != 2 or not chord_parts[0] or not chord_parts[1]:
            raise LayoutError(f"invalid simultaneous output binding '{head}'")
        out = parse_output_action(chord_parts[0])
        also = parse_output_action(chord_parts[1])
        if out is None or out == "none":
            raise LayoutError(f"unknown primary output '{chord_parts[0]}'")
        if also is None or also == "none":
            raise LayoutError(f"unknown secondary output '{chord_parts[1]}'")
        if also == out:
            raise LayoutError(f"duplicate simultaneous output '{out}'")
        if out == "open-editor" or also == "open-editor":
            raise LayoutError("open-editor cannot be combined with a secondary output")
    else:
        out = parse_output_action(head)
        if out is None:
            raise LayoutError(f"unknown output '{head}'")
        also = ""

    mode = "held"
    rate = DEFAULT_RAPID_RATE
    delay_ms = 0
    saw_mode = False
    saw_positional_param = False

    for tok in parts[1:]:
        if not tok:
            continue
        if "=" in tok:
            k_raw, v_raw = (s.strip() for s in tok.split("=", 1))
            k = k_raw.lower()
            if k == "also":
                sec = parse_output_action(v_raw)
                if sec is None:
                    raise LayoutError(f"unknown secondary output '{v_raw}'")
                if sec == "none":
                    also = ""
                else:
                    if out == "none":
                        raise LayoutError("secondary output requires a primary output")
                    if sec == "open-editor" or out == "open-editor":
                        raise LayoutError("open-editor cannot be combined with a secondary output")
                    if sec == out:
                        raise LayoutError(f"duplicate simultaneous output '{out}'")
                    also = sec
            elif k == "mode":
                pm = parse_button_mode_conf(v_raw)
                if pm is None:
                    raise LayoutError(f"unknown button mode '{v_raw}'")
                mode = pm
                saw_mode = True
            elif k == "rate":
                pr = _parse_int_strict(v_raw)
                if pr is None:
                    raise LayoutError(f"invalid rapid rate '{v_raw}'")
                rate = max(MIN_RAPID_RATE, min(MAX_RAPID_RATE, pr))
            elif k in ("delay", "delay_ms"):
                pd = _parse_int_strict(v_raw)
                if pd is None:
                    raise LayoutError(f"invalid delay '{v_raw}'")
                delay_ms = 0 if pd == 0 else max(MIN_DELAY_MS, min(MAX_DELAY_MS, pd))
            else:
                raise LayoutError(f"unknown binding attribute '{k}'")
            continue

        if not saw_mode:
            parsed_mode = parse_button_mode_conf(tok)
            if parsed_mode is None:
                raise LayoutError(f"unknown button mode '{tok}'")
            mode = parsed_mode
            saw_mode = True
        elif not saw_positional_param:
            parsed_param = _parse_int_strict(tok)
            if parsed_param is None:
                raise LayoutError(f"invalid mode parameter '{tok}'")
            saw_positional_param = True
            if mode in TIMED_BUTTON_MODES:
                delay_ms = 0 if parsed_param == 0 else max(MIN_DELAY_MS, min(MAX_DELAY_MS, parsed_param))
            else:
                rate = max(MIN_RAPID_RATE, min(MAX_RAPID_RATE, parsed_param))
        else:
            raise LayoutError(f"too many fields in button binding '{value}'")

    if out == "open-editor" and (mode != "held" or also):
        raise LayoutError("open-editor only supports normal held mode")

    b = ButtonBinding(output=out, mode=mode, rate_hz=rate, also=also, delay_ms=delay_ms)
    b.sanitize()
    return b


def _apply_conf_axis_kv(source: str, cfg: AxisConfig, key: str, val: str) -> None:
    k = key.strip().lower()
    if k == "target":
        t = parse_axis_target(val)
        if t is None or t not in AXIS_ALLOWED_TARGETS[source]:
            raise LayoutError(f"unsupported axis target '{val}' for {source}")
        cfg.target = t
        return
    if k == "deadzone":
        v = _parse_int_strict(val)
        if v is None:
            raise LayoutError(f"invalid deadzone '{val}'")
        cfg.deadzone = max(0, min(95, v))
        return
    if k == "sensitivity":
        v = _parse_int_strict(val)
        if v is None:
            raise LayoutError(f"invalid sensitivity '{val}'")
        cfg.sensitivity = max(1, min(300, v))
        return
    if k == "curve":
        c = parse_response_curve(val)
        if c is None:
            raise LayoutError(f"invalid curve '{val}'")
        cfg.curve = c
        return
    if k in ("invert_x", "invert-x"):
        b = _parse_bool_strict(val)
        if b is None:
            raise LayoutError(f"invalid invert_x '{val}'")
        cfg.invert_x = b
        return
    if k in ("invert_y", "invert-y"):
        b = _parse_bool_strict(val)
        if b is None:
            raise LayoutError(f"invalid invert_y '{val}'")
        cfg.invert_y = b
        return
    if k == "threshold":
        v = _parse_int_strict(val)
        if v is None:
            raise LayoutError(f"invalid threshold '{val}'")
        cfg.threshold = max(1, min(100, v))
        return
    if k in ("soft_threshold", "soft-threshold", "soft"):
        v = _parse_int_strict(val)
        if v is None or v < 0 or v > 99:
            raise LayoutError(f"invalid soft_threshold '{val}'")
        cfg.soft_threshold = v
        return
    if k == "activation":
        lower = val.strip().lower()
        if lower in ("", "always"):
            cfg.activation = lower
            return
        parsed = parse_button_source(lower)
        if parsed is None:
            raise LayoutError(f"unknown activation source '{val}'")
        cfg.activation = parsed
        return
    raise LayoutError(f"unknown axis option '{key}'")


def parse_conf_text(text: str, base: Optional[LinuxProfile] = None) -> LinuxProfile:
    """Parse a PadRelay Linux `.conf` string strictly.

    Comments (including `# Profile path: ...` emitted by `padrelay show`) are
    ignored so personal filesystem paths never enter the parsed profile.
    """
    if not isinstance(text, str):
        raise LayoutError("profile content must be text")
    raw_bytes = text.encode("utf-8")
    if len(raw_bytes) > MAX_CONF_BYTES:
        raise LayoutError("profile exceeds maximum size limit (512 KiB)")
    if "\x00" in text:
        raise LayoutError("profile contains invalid NUL bytes")

    p = base.clone() if base is not None else LinuxProfile.defaults()
    p.sets = []

    section_kind: Optional[str] = None
    current_axis = "left-stick"
    current_set_idx = 0
    saw_section = False

    def find_or_create_set(set_name: str) -> int:
        for idx, existing in enumerate(p.sets):
            if existing.name == set_name:
                return idx
        if len(p.sets) >= MAX_ACTION_SETS:
            raise LayoutError(f"too many action sets (max {MAX_ACTION_SETS})")
        p.sets.append(ActionSet(name=set_name))
        return len(p.sets) - 1

    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        if raw_line.endswith("\r"):
            raw_line = raw_line[:-1]
        for idx, ch in enumerate(raw_line):
            if ch in "#;":
                raw_line = raw_line[:idx]
                break
        line = raw_line.strip()
        if not line:
            continue

        if line.startswith("[") and line.endswith("]"):
            hdr = line[1:-1].strip()
            hdr_lower = hdr.lower()
            saw_section = True
            if hdr_lower == "general":
                section_kind = "general"
            elif hdr_lower == "buttons":
                section_kind = "buttons"
            elif hdr_lower.startswith("axis."):
                ax_name = hdr_lower[5:]
                if ax_name not in AXIS_SOURCE_SET:
                    raise LayoutError(f"line {line_no}: unknown axis section [{hdr}]")
                section_kind = "axis"
                current_axis = ax_name
            elif hdr_lower.startswith("set."):
                rest = hdr_lower[4:]
                if ".axis." in rest:
                    set_name, ax_name = rest.split(".axis.", 1)
                    if not set_name or ax_name not in AXIS_SOURCE_SET:
                        raise LayoutError(f"line {line_no}: invalid set axis section [{hdr}]")
                    try:
                        current_set_idx = find_or_create_set(set_name)
                    except LayoutError as exc:
                        raise LayoutError(f"line {line_no}: {exc}") from exc
                    section_kind = "set_axis"
                    current_axis = ax_name
                    if current_axis not in p.sets[current_set_idx].axes:
                        p.sets[current_set_idx].axes[current_axis] = copy.copy(p.axes[current_axis])
                else:
                    if not rest:
                        raise LayoutError(f"line {line_no}: empty action set name")
                    try:
                        current_set_idx = find_or_create_set(rest)
                    except LayoutError as exc:
                        raise LayoutError(f"line {line_no}: {exc}") from exc
                    section_kind = "set"
            else:
                raise LayoutError(f"line {line_no}: unknown section [{hdr}]")
            continue

        if "=" not in line:
            raise LayoutError(f"line {line_no}: expected key = value")
        key, val = (part.strip() for part in line.split("=", 1))
        klower = key.lower()

        if section_kind is None:
            raise LayoutError(f"line {line_no}: key outside section")
        if section_kind == "general":
            if klower == "name":
                p.name = val
            elif klower in ("rumble_scale", "rumble-scale"):
                v = _parse_int_strict(val)
                if v is None:
                    raise LayoutError(f"line {line_no}: invalid rumble_scale")
                p.rumble_scale = max(0, min(100, v))
            else:
                raise LayoutError(f"line {line_no}: unknown general option '{key}'")
        elif section_kind == "buttons":
            src = parse_button_source(key)
            if src is None:
                raise LayoutError(f"line {line_no}: unknown button source '{key}'")
            try:
                p.buttons[src] = _parse_conf_binding(val)
            except LayoutError as exc:
                raise LayoutError(f"line {line_no}: {exc}") from exc
        elif section_kind == "axis":
            try:
                _apply_conf_axis_kv(current_axis, p.axes[current_axis], key, val)
            except LayoutError as exc:
                raise LayoutError(f"line {line_no}: {exc}") from exc
        elif section_kind == "set":
            aset = p.sets[current_set_idx]
            if klower in ("trigger", "hold"):
                trig = parse_button_source(val)
                if trig is None or trig not in WINDOWS_CAN_ACTIVATE_LINUX:
                    raise LayoutError(f"line {line_no}: invalid trigger source '{val}'")
                aset.trigger = trig
            elif klower == "second":
                vlow = val.strip().lower()
                if vlow in ("", "none", "off"):
                    aset.second = ""
                else:
                    sec = parse_button_source(vlow)
                    if sec is None or sec not in WINDOWS_CAN_ACTIVATE_LINUX:
                        raise LayoutError(f"line {line_no}: invalid second trigger source '{val}'")
                    aset.second = sec
            elif klower == "toggle":
                b = _parse_bool_strict(val)
                if b is None:
                    raise LayoutError(f"line {line_no}: invalid toggle value")
                aset.toggle = b
            elif klower in ("hold_ms", "hold-ms"):
                v = _parse_int_strict(val)
                if v is None or v < 0 or v > MAX_HOLD_MS:
                    raise LayoutError(f"line {line_no}: invalid hold_ms '{val}'")
                aset.hold_ms = v
            else:
                src = parse_button_source(key)
                if src is None:
                    raise LayoutError(f"line {line_no}: unknown button source '{key}' in set")
                try:
                    aset.buttons[src] = _parse_conf_binding(val)
                except LayoutError as exc:
                    raise LayoutError(f"line {line_no}: {exc}") from exc
        elif section_kind == "set_axis":
            aset = p.sets[current_set_idx]
            try:
                _apply_conf_axis_kv(current_axis, aset.axes[current_axis], key, val)
            except LayoutError as exc:
                raise LayoutError(f"line {line_no}: {exc}") from exc

    if not saw_section:
        raise LayoutError("file does not contain any PadRelay profile sections")

    for aset in p.sets:
        if aset.second and aset.second == aset.trigger:
            raise LayoutError(f"action set '{aset.name}' cannot use '{aset.trigger}' as both trigger and second")

    p.sanitize()
    return p


def _append_axis_conf_lines(lines: List[str], section_header: str, ax: AxisConfig) -> None:
    lines.extend([
        section_header,
        f"target = {ax.target}",
        f"deadzone = {ax.deadzone}",
        f"sensitivity = {ax.sensitivity}",
        f"curve = {ax.curve}",
        f"invert_x = {'true' if ax.invert_x else 'false'}",
        f"invert_y = {'true' if ax.invert_y else 'false'}",
        f"threshold = {ax.threshold}",
    ])
    if ax.soft_threshold > 0:
        lines.append(f"soft_threshold = {ax.soft_threshold}")
    if ax.activation:
        lines.append(f"activation = {ax.activation}")
    lines.append("")


def serialize_conf_text(profile: LinuxProfile) -> str:
    """Serialize a clean, normalized Linux `.conf` (matches `profile.cpp`)."""
    clean = profile.clone()
    clean.sanitize()

    lines: List[str] = [
        "# PadRelay for Linux profile",
        "# Edit manually, with 'padrelay configure', or with 'padrelay map' / 'padrelay axis'.",
        "",
        "[general]",
        f"name = {clean.name}",
        f"rumble_scale = {clean.rumble_scale}",
        "",
        "[buttons]",
    ]
    for sid in BUTTON_SOURCE_ORDER:
        lines.append(f"{sid} = {clean.buttons[sid].format_conf()}")
    lines.append("")

    for aid in AXIS_SOURCE_ORDER:
        _append_axis_conf_lines(lines, f"[axis.{aid}]", clean.axes[aid])

    for aset in clean.sets:
        lines.append(f"[set.{aset.name}]")
        lines.append(f"trigger = {aset.trigger}")
        if aset.second:
            lines.append(f"second = {aset.second}")
        lines.append(f"toggle = {'true' if aset.toggle else 'false'}")
        if aset.hold_ms > 0:
            lines.append(f"hold_ms = {aset.hold_ms}")
        for sid in BUTTON_SOURCE_ORDER:
            if sid in aset.buttons:
                lines.append(f"{sid} = {aset.buttons[sid].format_conf()}")
        lines.append("")
        for aid in AXIS_SOURCE_ORDER:
            if aid in aset.axes:
                _append_axis_conf_lines(lines, f"[set.{aset.name}.axis.{aid}]", aset.axes[aid])

    return "\n".join(lines).rstrip("\n") + "\n"


# ---------------------------------------------------------------------------
# Safe Steam Controller VDF (`controller_mappings`) Parser & Converter
# ---------------------------------------------------------------------------

@dataclass
class _KVNode:
    key: str = ""
    value: str = ""
    children: List["_KVNode"] = field(default_factory=list)

    def child(self, key: str) -> "_KVNode":
        klow = key.lower()
        for c in self.children:
            if c.key == klow:
                return c
        return _KVNode()

    def get(self, key: str) -> str:
        return self.child(key).value


def _parse_steam_kv(text: str) -> _KVNode:
    """Iterative, token- and depth-bounded Valve KeyValues parser preserving duplicate keys."""
    bad = LayoutError("invalid or incomplete Steam text layout")
    if not isinstance(text, str) or "\x00" in text:
        raise bad
    if len(text.encode("utf-8")) > MAX_VDF_BYTES:
        raise LayoutError("Steam VDF exceeds the 4 MiB size limit")

    if text.startswith("\ufeff"):
        text = text[1:]

    root = _KVNode()
    stack: List[_KVNode] = [root]
    pending_key = ""
    count = 0
    n = len(text)
    i = 0

    while i < n:
        # Skip ASCII whitespace
        while i < n and text[i] in " \t\r\n":
            i += 1
        if i >= n:
            break

        # Skip `//` line comments
        if text[i] == "/" and i + 1 < n and text[i + 1] == "/":
            nl = text.find("\n", i + 2)
            if nl < 0:
                break
            i = nl + 1
            continue

        count += 1
        if count > MAX_VDF_TOKENS:
            raise bad

        parent = stack[-1]
        ch = text[i]
        if ch == "{":
            if not pending_key or len(stack) > MAX_VDF_DEPTH:
                raise bad
            node = _KVNode(key=pending_key)
            parent.children.append(node)
            stack.append(node)
            pending_key = ""
            i += 1
            continue

        if ch == "}":
            if pending_key or len(stack) == 1:
                raise bad
            stack.pop()
            i += 1
            continue

        if ch == '"':
            i += 1
            chars: List[str] = []
            while i < n and text[i] != '"':
                if text[i] == "\\" and i + 1 < n and text[i + 1] in ("\\", '"'):
                    i += 1
                chars.append(text[i])
                i += 1
            if i >= n:
                raise bad
            i += 1  # closing quote
            tok = "".join(chars)
        else:
            start = i
            while i < n and text[i] not in ' \t\r\n{}"':
                i += 1
            tok = text[start:i]

        if not pending_key:
            if not tok:
                raise bad
            pending_key = tok.lower()
        else:
            parent.children.append(_KVNode(key=pending_key, value=tok))
            pending_key = ""

    if pending_key or len(stack) != 1 or len(root.children) != 1:
        raise bad
    return root.children[0]


@dataclass(frozen=True)
class _SteamSwitch:
    key: str
    target: str
    delay: int


@dataclass
class _SteamPreset:
    name: str
    buttons: Dict[str, ButtonBinding]
    axes: Dict[str, AxisConfig]
    changes: List[_SteamSwitch] = field(default_factory=list)


def _steam_output(kind: str, name: str) -> str:
    """Convert a Steam VDF binding pair `(kind, name)` to a canonical PadRelay output ID."""
    if kind == "xinput_button":
        x_aliases = {
            "select": "back",
            "shoulder_left": "lb",
            "shoulder_right": "rb",
            "joystick_left": "ls",
            "joystick_right": "rs",
            "trigger_left": "lt",
            "trigger_right": "rt",
        }
        if name in x_aliases:
            return x_aliases[name]
        stripped = name[5:] if name.startswith("dpad_") else name
        if stripped in XBOX_OUTPUT_SET and stripped != "none":
            return stripped
        return ""

    if kind == "mouse_button":
        cand = f"mouse-{name}"
        if cand in ("mouse-left", "mouse-right", "mouse-middle", "mouse-back", "mouse-forward"):
            return cand
        return ""

    if kind == "mouse_wheel":
        if name == "scroll_up":
            return "wheel-up"
        if name == "scroll_down":
            return "wheel-down"
        return ""

    if kind == "key_press":
        k_aliases = {
            "return": "enter",
            "capslock": "caps_lock",
            "forward_slash": "/",
            "single_quote": "'",
            "backslash": "\\",
            "comma": ",",
            "period": ".",
            "semicolon": ";",
            "minus": "-",
            "equal": "=",
        }
        mapped = k_aliases.get(name, name)
        if mapped.endswith("_arrow"):
            mapped = mapped[:-6]
        mapped = mapped.replace("control", "ctrl")
        lookup_key = ("keyboard " + mapped.replace("_", " ")).lower()
        return _STEAM_KEY_LOOKUP.get(lookup_key, "")

    return ""


def _convert_steam_activators(
    preset: _SteamPreset,
    source_id: str,
    acts: _KVNode,
    limitations: List[str],
) -> ButtonBinding:
    result = ButtonBinding(output="none", mode="held", rate_hz=DEFAULT_RAPID_RATE)
    for act in acts.children:
        settings = act.child("settings")
        b = ButtonBinding(output="none", mode="held", rate_hz=DEFAULT_RAPID_RATE)

        if act.key == "soft_press":
            _add_limitation(
                limitations,
                f"{source_id} uses a physical press instead of a Steam pressure threshold.",
            )
        elif act.key == "full_press":
            pass
        elif act.key == "start_press":
            b.mode = "press"
        elif act.key in ("release", "release_press"):
            b.mode = "release"
        elif act.key == "long_press":
            if settings.get("long_press_time") != "0":
                b.mode = "long"
                b.delay_ms = 500
        elif act.key == "double_press":
            if settings.get("double_press_time") != "0":
                b.mode = "double"
                b.delay_ms = DEFAULT_DELAY_MS
        else:
            _add_limitation(limitations, f"{source_id} skipped {act.key}")
            continue

        if settings.get("toggle") == "1":
            b.mode = "toggle"
            b.delay_ms = 0
        if settings.get("hold_repeats") == "1":
            b.mode = "rapid-toggle" if settings.get("toggle") == "1" else "rapid"
            b.rate_hz = DEFAULT_RAPID_RATE
            b.delay_ms = 0
            _add_limitation(
                limitations,
                f"{BUTTON_SOURCE_LABELS[source_id]} repeats {DEFAULT_RAPID_RATE} times per second. "
                f"Adjust it if Steam's speed ({settings.get('repeat_rate')}) feels different.",
            )

        for cmd in act.child("bindings").children:
            if cmd.key != "binding":
                _add_limitation(limitations, f"Unsupported binding: {cmd.key}")
                continue
            raw = cmd.value.split(",", 1)[0]
            words = raw.lower().split()
            if len(words) < 2:
                _add_limitation(limitations, f"Skipped: {raw}")
                continue
            if words[0] == "controller_action" and words[1] == "change_preset" and len(words) >= 3:
                if act.key == "long_press":
                    delay = 500
                elif act.key == "full_press":
                    delay = 0
                else:
                    _add_limitation(limitations, f"Skipped set change on {act.key}")
                    continue
                preset.changes.append(_SteamSwitch(key=source_id, target=words[2], delay=delay))
                continue

            out = _steam_output(words[0], words[1])
            if not out:
                _add_limitation(limitations, f"{source_id} skipped: {raw}")
                continue
            if b.output == "none":
                b.output = out
            elif out != b.output and not b.also and out != "open-editor" and b.output != "open-editor":
                b.also = out
            else:
                _add_limitation(limitations, f"{source_id} skipped extra output: {raw}")

        if b.output == "none":
            continue
        if result.output == "none":
            result = b
            continue
        if (
            result.output == b.output
            and result.also == b.also
            and (
                (result.mode == "press" and b.mode == "release")
                or (result.mode == "release" and b.mode == "press")
            )
        ):
            result.mode = "press-release"
            continue
        _add_limitation(limitations, f"{source_id} skipped additional activator: {act.key}")

    result.sanitize()
    return result


def _convert_steam_group(
    preset: _SteamPreset,
    src: str,
    group: _KVNode,
    limitations: List[str],
) -> None:
    mode = group.get("mode").strip().lower()
    settings = group.child("settings")
    axis_entry = _STEAM_AXIS_GROUPS.get(src)
    analog = ""

    if axis_entry is not None:
        ax_id, prefix = axis_entry
        ax = copy.copy(preset.axes[ax_id])
        out_joy = settings.get("output_joystick").strip()
        if mode in ("joystick_move", "mouse_joystick"):
            ax.target = "left-stick"
            if ax_id in ("right-stick", "right-pad") or out_joy == "2":
                ax.target = "right-stick"
            if out_joy == "1":
                ax.target = "left-stick"
            if mode == "mouse_joystick":
                _add_limitation(
                    limitations,
                    f"{src} uses stick movement without Steam trackball physics.",
                )
        elif mode == "trigger":
            ax.threshold = 85
            ax.soft_threshold = 15
            out_trig = settings.get("output_trigger").strip()
            if out_trig == "1":
                ax.target = "left-trigger"
                analog = "lt"
            elif out_trig == "2":
                ax.target = "right-trigger"
                analog = "rt"
        elif mode == "joystick_mouse":
            ax.target = "mouse"
            ax.deadzone = 18
            _add_limitation(limitations, f"{src} uses PadRelay mouse speed.")
        elif mode == "absolute_mouse":
            ax.target = "mouse"
            _add_limitation(
                limitations,
                f"{src} uses relative mouse movement with PadRelay sensitivity.",
            )
        elif mode == "dpad":
            ax.target = "d-pad"
            if ax_id in ("left-stick", "right-stick"):
                ax.deadzone = 24
            elif settings.get("requires_click").strip() != "0":
                ax.target = "click-d-pad"
        elif mode == "single_button":
            pass
        else:
            _add_limitation(limitations, f"Movement skipped: {src} / {mode}")

        if ax.target not in AXIS_ALLOWED_TARGETS[ax_id]:
            ax.target = "off"
            _add_limitation(limitations, f"Unsupported movement: {src} / {mode}")
        if ax_id == "gyro" and ax.target != "off" and not ax.activation:
            ax.activation = "always"
        ax.sanitize(ax_id)
        preset.axes[ax_id] = ax
    elif src not in ("switch", "button_diamond", "dpad"):
        _add_limitation(limitations, f"Source skipped: {src}")
        return
    else:
        ax_id, prefix = "", ""

    inputs_node = group.child("inputs")
    for inp in inputs_node.children:
        if axis_entry is not None:
            if inp.key == "click":
                sid = f"{prefix}-click" if ax_id in ("left-pad", "right-pad") else prefix
            elif inp.key == "edge":
                sid = f"{prefix}-soft" if mode == "trigger" else ""
            elif inp.key == "touch":
                sid = f"{prefix}-touch" if prefix else ""
            elif mode == "dpad" and inp.key in _STEAM_BUTTONS and prefix:
                sid = f"{prefix}-{_STEAM_BUTTONS[inp.key]}"
            else:
                sid = ""
        else:
            sid = _STEAM_BUTTONS.get(inp.key, "")

        if sid not in BUTTON_SOURCE_SET:
            _add_limitation(limitations, f"Input skipped: {src} / {inp.key}")
            continue

        binding = _convert_steam_activators(preset, sid, inp.child("activators"), limitations)
        if binding.output != "none":
            if analog and binding.output == analog and binding.mode == "held" and not binding.also:
                continue
            if analog and (binding.output == analog or binding.also == analog):
                _add_limitation(
                    limitations,
                    f"{src} analog travel may mask digital presses.",
                )
            preset.buttons[sid] = binding

    if (
        axis_entry is not None
        and mode == "trigger"
        and prefix
        and not inputs_node.child("click").key
        and preset.buttons[f"{prefix}-soft"].output != "none"
    ):
        preset.buttons[prefix] = copy.copy(preset.buttons[f"{prefix}-soft"])


def import_steam_vdf_text(text: str) -> ConversionResult:
    """Safely convert a Steam `controller_mappings` VDF document to a Linux profile.

    Reports every skipped or approximated Steam feature in `limitations` so no
    conversion loss is ever silent. Never retains raw VDF blobs in `.conf`.
    """
    root = _parse_steam_kv(text)
    if root.key != "controller_mappings":
        raise LayoutError("choose a Steam controller_mappings VDF")

    raw_title = root.get("title")
    if not raw_title or raw_title.startswith("#"):
        raw_title = root.child("localization").child("english").get("title")
    title = steam_label(raw_title, "Steam controller layout")

    groups: Dict[str, _KVNode] = {}
    for child in root.children:
        if child.key == "group":
            groups[child.get("id")] = child

    limitations: List[str] = []
    presets: Dict[str, _SteamPreset] = {}
    order: List[str] = []
    uses = 0

    for child in root.children:
        if child.key != "preset":
            continue
        raw_id = child.get("id").strip()
        if not re.fullmatch(r"\d{1,6}", raw_id):
            raise LayoutError("invalid Steam preset index")
        preset_idx = int(raw_id)
        if preset_idx < 0 or preset_idx > 100000 or len(order) >= MAX_STEAM_PRESETS:
            raise LayoutError("invalid Steam preset index")

        num = str(preset_idx + 1)
        if num in presets:
            raise LayoutError("duplicate Steam preset")

        pname = child.get("name")
        action_title = root.child("actions").child(pname).get("title")
        if action_title:
            pname = action_title
        pname = steam_label(pname, f"Set {num}")
        if pname.lower() == "base":
            pname = f"Set {num}"

        # Steam leaves unassigned controls silent rather than passing Xbox buttons through.
        silent_buttons = {
            sid: ButtonBinding(output="none", mode="held", rate_hz=DEFAULT_RAPID_RATE)
            for sid in BUTTON_SOURCE_ORDER
        }
        silent_axes: Dict[str, AxisConfig] = {}
        for aid in AXIS_SOURCE_ORDER:
            ax = windows_default_axis_for(aid)
            ax.target = "off"
            if aid == "gyro":
                ax.activation = "always"
            silent_axes[aid] = ax

        sp = _SteamPreset(name=pname, buttons=silent_buttons, axes=silent_axes)
        presets[num] = sp
        order.append(num)

        seen_sources: set[str] = set()
        for entry in child.child("group_source_bindings").children:
            fields = entry.value.lower().split()
            if len(fields) < 2 or fields[1] == "inactive":
                continue
            grp = groups.get(entry.key)
            if grp is None or len(fields) != 2 or fields[1] != "active" or fields[0] in seen_sources:
                _add_limitation(limitations, f"Skipped missing or shifted group: {entry.value}")
                continue
            seen_sources.add(fields[0])
            uses += len(grp.child("inputs").children) + 1
            if uses > MAX_STEAM_INPUT_USES:
                raise LayoutError("too many Steam inputs")
            _convert_steam_group(sp, fields[0], grp, limitations)

    base = presets.get("1")
    if base is None:
        raise LayoutError("no default Steam preset")

    profile = LinuxProfile(
        name=sanitize_profile_name(title, fallback="Steam controller layout"),
        rumble_scale=100,
        buttons=copy.deepcopy(base.buttons),
        axes=copy.deepcopy(base.axes),
        sets=[],
    )

    used_set_names: set[str] = set()
    used_triggers: set[str] = set()
    paired_sets_count = 0
    dropped_extra_sets = 0

    for num in order:
        if num == "1":
            continue
        sp = presets[num]
        added = False
        for sw in base.changes:
            if sw.target != num:
                continue
            if _SteamSwitch(key=sw.key, target="1", delay=sw.delay) not in sp.changes:
                continue
            if sw.key not in WINDOWS_CAN_ACTIVATE_LINUX or sw.key in used_triggers:
                continue
            paired_sets_count += 1
            if len(profile.sets) >= MAX_ACTION_SETS:
                dropped_extra_sets += 1
                added = True
                break

            used_triggers.add(sw.key)
            conf_set_name = sanitize_conf_set_name(sp.name, used_set_names)
            diff_buttons = {
                sid: copy.copy(b)
                for sid, b in sp.buttons.items()
                if b != base.buttons[sid]
            }
            diff_axes = {
                aid: copy.copy(a)
                for aid, a in sp.axes.items()
                if a != base.axes[aid]
            }
            profile.sets.append(
                ActionSet(
                    name=conf_set_name,
                    trigger=sw.key,
                    toggle=True,
                    hold_ms=sw.delay,
                    buttons=diff_buttons,
                    axes=diff_axes,
                )
            )
            added = True
            if sw.delay != 0:
                _add_limitation(
                    limitations,
                    "A short tap keeps its normal action. You can change the hold time under Shortcut.",
                )
            if len(sp.changes) > 1:
                _add_limitation(
                    limitations,
                    f"Additional switches in {sp.name} were skipped.",
                )
            break

        if not added:
            _add_limitation(
                limitations,
                f"Skipped set {sp.name} — no matching two-way button switch.",
            )

    if len(base.changes) != paired_sets_count:
        _add_limitation(limitations, "Some Steam set changes could not be paired.")
    if dropped_extra_sets:
        _add_limitation(
            limitations,
            f"PadRelay supports up to {MAX_ACTION_SETS} action sets; {dropped_extra_sets} extra set(s) were omitted.",
        )

    _add_limitation(
        limitations,
        "PadRelay uses its own timing and movement settings. Steam haptics are skipped.",
    )

    profile.sanitize()
    return ConversionResult(
        profile=profile,
        title=title,
        source_format="steam-vdf",
        limitations=limitations,
    )


# ---------------------------------------------------------------------------
# Windows PadRelay JSON (`padrelay-layout-1`) <-> Linux conversion
# ---------------------------------------------------------------------------

def _check_json_complexity(raw: bytes) -> None:
    """Bound JSON nesting and container count before full decoding."""
    if len(raw) > MAX_JSON_BYTES or b"\x00" in raw:
        raise LayoutError("JSON layout exceeds size limit (8 MiB) or contains invalid bytes")
    if raw.count(b",") < MAX_LAYOUT_ROWS:
        return

    in_str = False
    escaped = False
    depth = 0
    containers = 0
    for byte in raw:
        if in_str:
            if escaped:
                escaped = False
            elif byte == 0x5C:  # backslash
                escaped = True
            elif byte == 0x22:  # quote
                in_str = False
            continue
        if byte == 0x22:
            in_str = True
        elif byte in (0x7B, 0x5B):  # { or [
            depth += 1
            containers += 1
            if depth > MAX_JSON_DEPTH or containers > MAX_JSON_OBJECTS:
                raise LayoutError("this JSON layout is too complex or deeply nested")
        elif byte in (0x7D, 0x5D):  # } or ]
            depth -= 1


def _reject_json_constant(token: str) -> Any:
    raise LayoutError(f"invalid JSON number constant '{token}'")


def _lookup_ci(mapping: Dict[str, Any], *names: str) -> Tuple[Optional[str], Any]:
    lowered = {k.lower(): k for k in mapping}
    for name in names:
        actual = lowered.get(name.lower())
        if actual is not None:
            return actual, mapping[actual]
    return None, None


def _is_known_windows_action(action_id: str) -> bool:
    if action_id == "":
        return True
    return action_id != "none" and action_id in ALL_OUTPUT_SET


def _convert_windows_binding(
    source_id: str,
    raw_binding: Any,
) -> ButtonBinding:
    """Convert one Windows `binding` object losslessly to Linux `ButtonBinding`."""
    if not isinstance(raw_binding, dict):
        raise LayoutError(f"invalid button binding for '{source_id}'")

    allowed_keys = {"output", "also", "mode", "rate", "delayms"}
    for key in raw_binding:
        if key.lower() not in allowed_keys:
            raise LayoutError(f"unknown field '{key}' in button binding for '{source_id}'")

    _, output_val = _lookup_ci(raw_binding, "output")
    _, also_val = _lookup_ci(raw_binding, "also")
    _, mode_val = _lookup_ci(raw_binding, "mode")
    _, rate_val = _lookup_ci(raw_binding, "rate")
    _, delay_val = _lookup_ci(raw_binding, "delayMs")

    output_str = "" if output_val is None else output_val
    also_str = "" if also_val is None else also_val
    mode_str = "held" if mode_val is None else mode_val

    if not isinstance(output_str, str) or not isinstance(also_str, str) or not isinstance(mode_str, str):
        raise LayoutError(f"invalid button binding types for '{source_id}'")
    if not _is_known_windows_action(output_str):
        raise LayoutError(f"unknown output '{output_str}' for '{source_id}'")
    if also_str and (not _is_known_windows_action(also_str) or not output_str or also_str == output_str):
        raise LayoutError(f"invalid secondary output '{also_str}' for '{source_id}'")
    if mode_str not in WINDOWS_BUTTON_MODES:
        raise LayoutError(f"invalid button mode '{mode_str}' for '{source_id}'")
    if also_str == "open-editor" or (output_str == "open-editor" and (also_str != "" or mode_str != "held")):
        raise LayoutError(f"open-editor must be used alone with held mode for '{source_id}'")

    rate = DEFAULT_RAPID_RATE
    if mode_str in ("rapid-held", "rapid-toggle"):
        if rate_val is None or not _is_strict_int(rate_val) or rate_val < MIN_RAPID_RATE or rate_val > MAX_RAPID_RATE:
            raise LayoutError(f"rapid rate out of range (1–25) for '{source_id}'")
        rate = rate_val
    elif rate_val is not None:
        if not _is_strict_int(rate_val):
            raise LayoutError(f"invalid rapid rate for '{source_id}'")
        rate = max(MIN_RAPID_RATE, min(MAX_RAPID_RATE, rate_val))

    delay_ms = 0
    if delay_val is not None:
        if not _is_strict_int(delay_val):
            raise LayoutError(f"invalid delayMs for '{source_id}'")
        if delay_val != 0 and (delay_val < MIN_DELAY_MS or delay_val > MAX_DELAY_MS):
            raise LayoutError(f"delayMs out of range (50–3000) for '{source_id}'")
        delay_ms = delay_val

    if output_str == "":
        return ButtonBinding(output="none", mode="held", rate_hz=DEFAULT_RAPID_RATE)

    linux_mode = "rapid" if mode_str == "rapid-held" else mode_str
    b = ButtonBinding(
        output=output_str,
        mode=linux_mode,
        rate_hz=rate,
        also=also_str,
        delay_ms=delay_ms if linux_mode in TIMED_BUTTON_MODES else 0,
    )
    b.sanitize()
    return b


def _convert_windows_axis(
    axis_id: str,
    raw_axis: Any,
) -> AxisConfig:
    """Convert one Windows `axisOptions` object losslessly to Linux `AxisConfig`."""
    if not isinstance(raw_axis, dict):
        raise LayoutError(f"invalid axis settings for '{axis_id}'")

    allowed_keys = {
        "soft", "target", "deadzone", "sensitivity", "curve",
        "invertx", "inverty", "threshold", "activation",
    }
    for key in raw_axis:
        if key.lower() not in allowed_keys:
            raise LayoutError(f"unknown field '{key}' in axis '{axis_id}'")

    _, target_val = _lookup_ci(raw_axis, "target")
    _, dz_val = _lookup_ci(raw_axis, "deadzone")
    _, sens_val = _lookup_ci(raw_axis, "sensitivity")
    _, curve_val = _lookup_ci(raw_axis, "curve")
    _, invx_val = _lookup_ci(raw_axis, "invertX")
    _, invy_val = _lookup_ci(raw_axis, "invertY")
    _, thresh_val = _lookup_ci(raw_axis, "threshold")
    _, soft_val = _lookup_ci(raw_axis, "soft")
    _, act_val = _lookup_ci(raw_axis, "activation")

    win_def = windows_default_axis_for(axis_id)
    linux_def = default_axis_for(axis_id)
    axis_label = AXIS_SOURCE_LABELS[axis_id]

    target = win_def.target if target_val is None else target_val
    if not isinstance(target, str) or target not in AXIS_ALLOWED_TARGETS[axis_id]:
        raise LayoutError(f"invalid target '{target}' for {axis_label}")

    dz = 0 if dz_val is None else dz_val
    sens = 100 if sens_val is None else sens_val
    curve = "linear" if curve_val is None else curve_val
    inv_x = False if invx_val is None else invx_val
    inv_y = False if invy_val is None else invy_val
    thresh = 0 if thresh_val is None else thresh_val
    soft = 0 if soft_val is None else soft_val
    act = "" if act_val is None else act_val

    if not _is_strict_int(dz) or dz < 0 or dz > 95:
        raise LayoutError(f"{axis_label} deadzone must be 0–95%")
    if not _is_strict_int(sens) or sens < 1 or sens > 300:
        raise LayoutError(f"{axis_label} sensitivity must be 1–300%")
    if not isinstance(curve, str) or curve not in RESPONSE_CURVES:
        raise LayoutError(f"invalid curve '{curve}' for {axis_label}")
    if not isinstance(inv_x, bool) or not isinstance(inv_y, bool):
        raise LayoutError(f"invalid invert flag for {axis_label}")
    if not _is_strict_int(thresh) or thresh < 0 or thresh > 100:
        raise LayoutError(f"invalid threshold for {axis_label}")
    if not _is_strict_int(soft) or soft < 0 or soft > 100:
        raise LayoutError(f"invalid soft trigger threshold for {axis_label}")
    if not isinstance(act, str):
        raise LayoutError(f"invalid activation for {axis_label}")
    if axis_id == "gyro" and act != "" and act not in BUTTON_SOURCE_SET:
        raise LayoutError(f"invalid gyro activation button '{act}'")

    if axis_id in ("left-trigger", "right-trigger"):
        effective_thresh = thresh if thresh > 0 else 70
        if effective_thresh < 1 or effective_thresh > 100 or soft >= effective_thresh:
            raise LayoutError(f"{axis_label} full pull must exceed soft pull and be 1–100%")
        effective_soft = soft
    else:
        effective_thresh = thresh if thresh > 0 else linux_def.threshold
        effective_soft = 0

    linux_act = ""
    if axis_id == "gyro":
        # Windows empty activation means always-on; preserve explicitly on Linux
        # because Linux defaults gyro activation to "lt".
        linux_act = "always" if act == "" else act

    cfg = AxisConfig(
        target=target,
        deadzone=dz,
        sensitivity=sens,
        curve=curve,
        invert_x=inv_x,
        invert_y=inv_y,
        threshold=effective_thresh,
        activation=linux_act,
        soft_threshold=effective_soft,
    )
    cfg.sanitize(axis_id)
    return cfg


def import_windows_json_text(text: str) -> ConversionResult:
    """Parse a Windows PadRelay `padrelay-layout-1` JSON string into a Linux profile.

    Transfers all newly supported Linux actions, chords, modes, soft-pull thresholds,
    mouse targets, and touch/stick-direction sources losslessly while explicitly
    ignoring personal paths, embedded raw `SteamVDF` attachments, attached `sounds`,
    and Windows-only overlay/audio/haptic set feedback with clear limitations.
    """
    if not isinstance(text, str):
        raise LayoutError("JSON content must be text")
    raw_bytes = text.encode("utf-8")
    _check_json_complexity(raw_bytes)

    try:
        doc = json.loads(text, parse_constant=_reject_json_constant)
    except LayoutError:
        raise
    except Exception as exc:
        raise LayoutError("choose a valid PadRelay layout exported as JSON") from exc

    if not isinstance(doc, dict):
        raise LayoutError("choose a PadRelay layout exported as JSON")

    allowed_top = {"format", "title", "profile", "notes", "steamvdf", "sounds"}
    for key in doc:
        if key.lower() not in allowed_top:
            raise LayoutError("choose a portable PadRelay layout (padrelay-layout-1 JSON)")

    _, fmt = _lookup_ci(doc, "format")
    if fmt != WINDOWS_LAYOUT_FORMAT:
        raise LayoutError("expected a portable PadRelay layout (format: padrelay-layout-1)")

    _, raw_profile = _lookup_ci(doc, "Profile", "profile")
    if not isinstance(raw_profile, dict):
        raise LayoutError("layout file is missing its Profile section")

    _, raw_title = _lookup_ci(doc, "Title", "title")
    if raw_title is not None:
        if not is_safe_label(raw_title, max_len=128):
            raise LayoutError("invalid layout title")
        title = raw_title.strip() or "Untitled layout"
    else:
        title = "Untitled layout"

    limitations: List[str] = []
    source_notes: List[str] = []

    _, raw_notes = _lookup_ci(doc, "Notes", "notes")
    if raw_notes is not None:
        if not isinstance(raw_notes, list) or len(raw_notes) > 128:
            raise LayoutError("invalid layout notes")
        for note in raw_notes:
            if not isinstance(note, str) or len(note) > 512 or "\x00" in note:
                raise LayoutError("invalid layout note")
            clean_note = note.strip()
            if clean_note:
                source_notes.append(clean_note)

    _, raw_vdf = _lookup_ci(doc, "SteamVDF", "steamVDF")
    if raw_vdf:
        _add_limitation(
            limitations,
            "Embedded raw Steam VDF attachment is not stored in Linux .conf profiles and was omitted.",
        )

    _, raw_sounds = _lookup_ci(doc, "sounds", "Sounds")
    if raw_sounds is not None:
        if not isinstance(raw_sounds, dict):
            raise LayoutError("invalid sounds section in layout")
        if len(raw_sounds) > 0:
            _add_limitation(
                limitations,
                f"Attached custom audio ({len(raw_sounds)} sound file(s)) is not supported on Linux "
                f"and was not imported.",
            )

    allowed_profile_keys = {
        "title", "gamerumblereduction", "sets", "executable", "aliases", "bindings", "axes",
    }
    for key in raw_profile:
        if key.lower() not in allowed_profile_keys:
            raise LayoutError(f"unknown field '{key}' in Profile")

    # Never import personal paths or local game title from Profile
    _, p_exec = _lookup_ci(raw_profile, "executable")
    _, p_aliases = _lookup_ci(raw_profile, "aliases")
    _, p_title = _lookup_ci(raw_profile, "title")
    if p_exec or p_aliases:
        _add_limitation(
            limitations,
            "Windows game executable paths and aliases are not used on Linux and were ignored.",
        )
    if p_title:
        _add_limitation(
            limitations,
            "Windows local game title was ignored.",
        )

    profile = LinuxProfile.defaults()
    profile.name = sanitize_profile_name(title, fallback="default")

    _, rumble_red = _lookup_ci(raw_profile, "gameRumbleReduction")
    if rumble_red is not None:
        if not _is_strict_int(rumble_red) or rumble_red < 0 or rumble_red > 100:
            raise LayoutError("invalid gameRumbleReduction value (expected 0–100)")
        profile.rumble_scale = max(0, min(100, 100 - rumble_red))

    _, raw_bindings = _lookup_ci(raw_profile, "bindings")
    if raw_bindings is not None:
        if not isinstance(raw_bindings, dict) or len(raw_bindings) > MAX_LAYOUT_ROWS:
            raise LayoutError("invalid bindings map in Profile")
        for src_id, raw_b in raw_bindings.items():
            if not isinstance(src_id, str) or src_id not in BUTTON_SOURCE_SET:
                raise LayoutError(f"unknown button source '{src_id}'")
            profile.buttons[src_id] = _convert_windows_binding(src_id, raw_b)

    _, raw_axes = _lookup_ci(raw_profile, "axes")
    if raw_axes is not None:
        if not isinstance(raw_axes, dict):
            raise LayoutError("invalid axes map in Profile")
        for ax_id, raw_ax in raw_axes.items():
            if not isinstance(ax_id, str) or ax_id not in AXIS_SOURCE_SET:
                raise LayoutError(f"unknown axis source '{ax_id}'")
            profile.axes[ax_id] = _convert_windows_axis(ax_id, raw_ax)

    # On Windows, ls-*/rs-* default to unassigned ("") whereas Linux defaults them to D-pad directions.
    # When a stick is actively configured as D-pad in Windows JSON, preserve omitted directions as unassigned.
    explicit_bindings = set(raw_bindings.keys()) if isinstance(raw_bindings, dict) else set()
    if profile.axes["left-stick"].target == "d-pad":
        for d in ("ls-up", "ls-down", "ls-left", "ls-right"):
            if d not in explicit_bindings:
                profile.buttons[d] = ButtonBinding(output="none")
    if profile.axes["right-stick"].target == "d-pad":
        for d in ("rs-up", "rs-down", "rs-left", "rs-right"):
            if d not in explicit_bindings:
                profile.buttons[d] = ButtonBinding(output="none")

    _, raw_sets = _lookup_ci(raw_profile, "sets")
    if raw_sets is not None:
        if not isinstance(raw_sets, list):
            raise LayoutError("invalid action sets list in Profile")
        if len(raw_sets) > 64:
            raise LayoutError("too many action sets in layout")

        used_set_names: set[str] = set()
        used_masks: set[frozenset[str]] = set()
        dropped_extra = 0

        for idx, raw_set in enumerate(raw_sets):
            if not isinstance(raw_set, dict):
                raise LayoutError(f"invalid action set at index {idx}")
            allowed_set_keys = {
                "onsound", "offsound", "vibration", "pulsems", "notice",
                "second", "toggle", "holdms", "name", "hold", "bindings", "axes",
            }
            for key in raw_set:
                if key.lower() not in allowed_set_keys:
                    raise LayoutError(f"unknown field '{key}' in action set")

            _, s_name = _lookup_ci(raw_set, "name")
            _, s_hold = _lookup_ci(raw_set, "hold")
            _, s_second = _lookup_ci(raw_set, "second")
            _, s_toggle = _lookup_ci(raw_set, "toggle")
            _, s_holdms = _lookup_ci(raw_set, "holdMs")
            _, s_onsound = _lookup_ci(raw_set, "onSound")
            _, s_offsound = _lookup_ci(raw_set, "offSound")
            _, s_vib = _lookup_ci(raw_set, "vibration")
            _, s_pulse = _lookup_ci(raw_set, "pulseMs")
            _, s_notice = _lookup_ci(raw_set, "notice")
            _, s_bindings = _lookup_ci(raw_set, "bindings")
            _, s_axes = _lookup_ci(raw_set, "axes")

            if (
                not isinstance(s_name, str)
                or not s_name.strip()
                or s_name.strip().lower() == "base"
                or not is_safe_label(s_name, max_len=128)
            ):
                raise LayoutError(f"invalid name for action set {idx + 1}")
            if not isinstance(s_hold, str) or s_hold not in BUTTON_SOURCE_SET:
                raise LayoutError(f"invalid hold button for action set '{s_name}'")
            second_str = "" if s_second is None else s_second
            if not isinstance(second_str, str) or (
                second_str != "" and (second_str not in BUTTON_SOURCE_SET or second_str == s_hold)
            ):
                raise LayoutError(f"invalid second button for action set '{s_name}'")
            if s_toggle is not None and not isinstance(s_toggle, bool):
                raise LayoutError(f"invalid toggle flag for action set '{s_name}'")
            if s_holdms is not None and (not _is_strict_int(s_holdms) or s_holdms < 0 or s_holdms > MAX_HOLD_MS):
                raise LayoutError(f"invalid holdMs for action set '{s_name}'")

            if len(profile.sets) >= MAX_ACTION_SETS:
                dropped_extra += 1
                continue

            prefix = f"Set '{s_name.strip()}' — "
            feedback_parts = []
            if s_onsound or s_offsound:
                feedback_parts.append("sound cues")
            if s_vib or s_pulse:
                feedback_parts.append("haptic pulse")
            if s_notice:
                feedback_parts.append("overlay notice")
            if feedback_parts:
                _add_limitation(
                    limitations,
                    f"{prefix}Windows feedback ({', '.join(feedback_parts)}) is not supported on Linux "
                    f"and was omitted.",
                )

            chord_mask = frozenset({s_hold, second_str} - {""})
            if chord_mask in used_masks:
                chord_lbl = BUTTON_SOURCE_LABELS[s_hold] + (
                    f" + {BUTTON_SOURCE_LABELS[second_str]}" if second_str else ""
                )
                _add_limitation(
                    limitations,
                    f"{prefix}trigger '{chord_lbl}' is also used by an earlier action set.",
                )
            used_masks.add(chord_mask)

            set_conf_name = sanitize_conf_set_name(s_name, used_set_names)
            aset = ActionSet(
                name=set_conf_name,
                trigger=s_hold,
                toggle=bool(s_toggle) if s_toggle is not None else False,
                second=second_str,
                hold_ms=int(s_holdms) if s_holdms is not None else 0,
            )

            if s_bindings is not None:
                if not isinstance(s_bindings, dict) or len(s_bindings) > MAX_LAYOUT_ROWS:
                    raise LayoutError(f"invalid bindings in action set '{s_name}'")
                for src_id, raw_b in s_bindings.items():
                    if not isinstance(src_id, str) or src_id not in BUTTON_SOURCE_SET:
                        raise LayoutError(f"unknown button source '{src_id}' in action set '{s_name}'")
                    aset.buttons[src_id] = _convert_windows_binding(src_id, raw_b)

            if s_axes is not None:
                if not isinstance(s_axes, dict):
                    raise LayoutError(f"invalid axes in action set '{s_name}'")
                for ax_id, raw_ax in s_axes.items():
                    if not isinstance(ax_id, str) or ax_id not in AXIS_SOURCE_SET:
                        raise LayoutError(f"unknown axis source '{ax_id}' in action set '{s_name}'")
                    aset.axes[ax_id] = _convert_windows_axis(ax_id, raw_ax)

            profile.sets.append(aset)

        if dropped_extra:
            _add_limitation(
                limitations,
                f"Linux supports up to {MAX_ACTION_SETS} action sets; {dropped_extra} extra set(s) were omitted.",
            )

    profile.sanitize()
    return ConversionResult(
        profile=profile,
        title=title,
        source_format="windows-json",
        limitations=limitations,
        source_notes=source_notes,
    )


def _binding_to_windows_dict(b: ButtonBinding) -> Dict[str, Any]:
    out = "" if b.output == "none" else b.output
    if out == "":
        return {"output": "", "mode": "held"}
    win_mode = "rapid-held" if b.mode == "rapid" else b.mode
    entry: Dict[str, Any] = {"output": out, "mode": win_mode}
    if b.also:
        entry["also"] = b.also
    if b.mode in RAPID_BUTTON_MODES:
        entry["rate"] = b.rate_hz
    elif b.mode in TIMED_BUTTON_MODES and b.delay_ms > 0:
        entry["delayMs"] = b.delay_ms
    return entry


def _axis_to_windows_dict(axis_id: str, ax: AxisConfig) -> Dict[str, Any]:
    entry: Dict[str, Any] = {
        "target": ax.target,
        "deadzone": ax.deadzone,
        "sensitivity": ax.sensitivity,
        "curve": ax.curve,
    }
    if ax.invert_x:
        entry["invertX"] = True
    if ax.invert_y:
        entry["invertY"] = True
    if axis_id in ("left-trigger", "right-trigger"):
        entry["threshold"] = ax.threshold
        if ax.soft_threshold > 0:
            entry["soft"] = ax.soft_threshold
    if axis_id == "gyro" and ax.activation and ax.activation != "always":
        entry["activation"] = ax.activation
    return entry


def export_windows_json(profile: LinuxProfile, title: Optional[str] = None) -> JsonExportResult:
    """Convert a Linux profile to a strictly valid Windows `padrelay-layout-1` JSON.

    Ensures the exported JSON passes every check in Windows `standalone/layout.go`
    and `standalone/profiles.go` without personal paths or sounds, and lists any
    lossy adjustments in `limitations`.
    """
    raw_sets_pre_sanitize = copy.deepcopy(profile.sets[:MAX_ACTION_SETS])
    clean = profile.clone()
    clean.sanitize()
    defaults = LinuxProfile.defaults()

    export_title = sanitize_profile_name(
        title if title is not None else clean.name,
        fallback="PadRelay layout",
        max_len=128,
    )
    limitations: List[str] = []

    win_profile: Dict[str, Any] = {}

    raw_reduction = 100 - clean.rumble_scale
    rounded_reduction = max(0, min(100, int(round(raw_reduction / 25.0)) * 25))
    if raw_reduction != rounded_reduction:
        _add_limitation(
            limitations,
            f"Rumble strength ({clean.rumble_scale}%) will be rounded to {100 - rounded_reduction}% "
            f"(Windows PadRelay uses 25% steps).",
        )
    if rounded_reduction != 0:
        win_profile["gameRumbleReduction"] = rounded_reduction

    # Base button overrides relative to Windows defaults (note: on Windows ls-*/rs-* default to "",
    # so emit them explicitly when the corresponding stick uses target="d-pad").
    ls_uses_dpad = clean.axes["left-stick"].target == "d-pad" or any(
        s.axes.get("left-stick", clean.axes["left-stick"]).target == "d-pad" for s in clean.sets
    )
    rs_uses_dpad = clean.axes["right-stick"].target == "d-pad" or any(
        s.axes.get("right-stick", clean.axes["right-stick"]).target == "d-pad" for s in clean.sets
    )
    win_bindings: Dict[str, Any] = {}
    for sid in BUTTON_SOURCE_ORDER:
        b = clean.buttons[sid]
        if sid.startswith("ls-") and sid.split("-", 1)[1] in ("up", "down", "left", "right"):
            if ls_uses_dpad:
                if b.output != "none":
                    win_bindings[sid] = _binding_to_windows_dict(b)
            elif b != defaults.buttons[sid]:
                win_bindings[sid] = _binding_to_windows_dict(b)
        elif sid.startswith("rs-") and sid.split("-", 1)[1] in ("up", "down", "left", "right"):
            if rs_uses_dpad:
                if b.output != "none":
                    win_bindings[sid] = _binding_to_windows_dict(b)
            elif b != defaults.buttons[sid]:
                win_bindings[sid] = _binding_to_windows_dict(b)
        elif b != defaults.buttons[sid]:
            win_bindings[sid] = _binding_to_windows_dict(b)
    if win_bindings:
        win_profile["bindings"] = win_bindings

    # Base axes (emit explicitly when differing from Windows defaults)
    win_axes: Dict[str, Any] = {}
    for aid in AXIS_SOURCE_ORDER:
        ax = clean.axes[aid]
        win_def = windows_default_axis_for(aid)
        if aid in ("left-stick", "right-stick", "left-pad", "right-pad"):
            if ax.target in ("d-pad", "click-d-pad") and ax.threshold != default_axis_for(aid).threshold:
                _add_limitation(
                    limitations,
                    f"{AXIS_SOURCE_LABELS[aid]}: directional threshold ({ax.threshold}%) is Linux-specific; "
                    f"Windows uses deadzone for D-pad activation.",
                )
        converted_ax = _axis_to_windows_dict(aid, ax)
        default_ax_dict = _axis_to_windows_dict(aid, win_def)
        if converted_ax != default_ax_dict:
            win_axes[aid] = converted_ax
    if win_axes:
        win_profile["axes"] = win_axes

    # Action sets (enforce Windows unique names, unique trigger/chord masks, non-"Base", and canActivate)
    win_sets: List[Dict[str, Any]] = []
    seen_names_ci: set[str] = set()
    seen_masks: set[frozenset[str]] = set()

    for raw_s, aset in zip(raw_sets_pre_sanitize, clean.sets):
        raw_trig = parse_button_source(raw_s.trigger) if raw_s.trigger else None
        if raw_trig is None or raw_trig not in WINDOWS_CAN_ACTIVATE_LINUX:
            bad_lbl = BUTTON_SOURCE_LABELS.get(raw_trig or raw_s.trigger, raw_s.trigger)
            _add_limitation(
                limitations,
                f"Action set '{aset.name}': trigger '{bad_lbl}' "
                f"cannot activate a set on Windows; set was omitted.",
            )
            continue

        raw_sec = parse_button_source(raw_s.second) if raw_s.second else None
        if raw_s.second and (raw_sec is None or raw_sec not in WINDOWS_CAN_ACTIVATE_LINUX):
            bad_sec_lbl = BUTTON_SOURCE_LABELS.get(raw_sec or raw_s.second, raw_s.second)
            _add_limitation(
                limitations,
                f"Action set '{aset.name}': second chord button '{bad_sec_lbl}' "
                f"cannot activate a set on Windows and was omitted.",
            )
            second_btn = ""
        else:
            second_btn = aset.second

        mask = frozenset({aset.trigger, second_btn} - {""})
        if mask in seen_masks:
            chord_lbl = BUTTON_SOURCE_LABELS[aset.trigger] + (
                f" + {BUTTON_SOURCE_LABELS[second_btn]}" if second_btn else ""
            )
            _add_limitation(
                limitations,
                f"Action set '{aset.name}': duplicate trigger '{chord_lbl}' "
                f"is not supported on Windows; set was omitted.",
            )
            continue
        seen_masks.add(mask)

        win_set_name = aset.name
        if win_set_name.lower() == "base":
            win_set_name = "Base layer"
            _add_limitation(
                limitations,
                "Action set 'base' was renamed to 'Base layer' (Windows reserves the name 'Base').",
            )
        base_name = win_set_name
        suffix = 2
        while win_set_name.lower() in seen_names_ci:
            win_set_name = f"{base_name} {suffix}"
            suffix += 1
        seen_names_ci.add(win_set_name.lower())

        set_obj: Dict[str, Any] = {
            "name": win_set_name,
            "hold": aset.trigger,
        }
        if second_btn:
            set_obj["second"] = second_btn
        if aset.toggle:
            set_obj["toggle"] = True
        if aset.hold_ms > 0:
            set_obj["holdMs"] = aset.hold_ms
        if aset.buttons:
            set_obj["bindings"] = {
                sid: _binding_to_windows_dict(aset.buttons[sid])
                for sid in BUTTON_SOURCE_ORDER
                if sid in aset.buttons
            }
        if aset.axes:
            set_axes: Dict[str, Any] = {}
            for aid in AXIS_SOURCE_ORDER:
                if aid in aset.axes:
                    ax = aset.axes[aid]
                    if aid in ("left-stick", "right-stick", "left-pad", "right-pad"):
                        if ax.target in ("d-pad", "click-d-pad") and ax.threshold != default_axis_for(aid).threshold:
                            _add_limitation(
                                limitations,
                                f"Set '{aset.name}' — {AXIS_SOURCE_LABELS[aid]}: directional threshold "
                                f"({ax.threshold}%) is Linux-specific.",
                            )
                    set_axes[aid] = _axis_to_windows_dict(aid, ax)
            if set_axes:
                set_obj["axes"] = set_axes
        win_sets.append(set_obj)

    if win_sets:
        win_profile["sets"] = win_sets

    payload: Dict[str, Any] = {
        "format": WINDOWS_LAYOUT_FORMAT,
        "Title": export_title,
        "Profile": win_profile,
    }
    text = json.dumps(payload, indent=2, ensure_ascii=False) + "\n"
    if len(text.encode("utf-8")) > MAX_JSON_BYTES:
        raise LayoutError("exported JSON exceeds maximum size limit")
    return JsonExportResult(payload=payload, text=text, limitations=limitations)


# ---------------------------------------------------------------------------
# Bounded local file I/O, live-config protection, and personal presets
# ---------------------------------------------------------------------------

def config_base_dir() -> Path:
    xdg = os.environ.get("XDG_CONFIG_HOME", "").strip()
    if xdg:
        return Path(xdg) / "padrelay"
    return Path.home() / ".config" / "padrelay"


def live_profile_path() -> Path:
    return config_base_dir() / "profile.conf"


def layouts_dir() -> Path:
    return config_base_dir() / "layouts"


def read_bounded_local_file(path: str | Path, max_bytes: int) -> bytes:
    """Safely read a regular local file up to `max_bytes` without blocking on FIFOs."""
    p = Path(path)
    flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(str(p), flags)
    except OSError as exc:
        raise LayoutError(f"could not open file: {exc.strerror or exc}") from exc
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode):
            raise LayoutError("choose a regular local file")
        if st.st_size > max_bytes:
            limit_label = (
                f"{max_bytes // 1024} KiB"
                if max_bytes < 1024 * 1024
                else f"{max_bytes // (1024 * 1024)} MiB"
            )
            raise LayoutError(f"file exceeds the {limit_label} size limit")
        chunks: List[bytes] = []
        total = 0
        while True:
            chunk = os.read(fd, min(65536, max_bytes - total + 1))
            if not chunk:
                break
            total += len(chunk)
            if total > max_bytes:
                limit_label = (
                    f"{max_bytes // 1024} KiB"
                    if max_bytes < 1024 * 1024
                    else f"{max_bytes // (1024 * 1024)} MiB"
                )
                raise LayoutError(f"file exceeds the {limit_label} size limit")
            chunks.append(chunk)
        data = b"".join(chunks)
    finally:
        os.close(fd)

    if b"\x00" in data:
        raise LayoutError("file contains binary/NUL data")
    return data


def _same_path_or_file(candidate: Path, protected: Path) -> bool:
    try:
        if os.path.realpath(str(candidate)) == os.path.realpath(str(protected)):
            return True
    except OSError:
        pass
    try:
        if candidate.exists() and protected.exists() and os.path.samefile(candidate, protected):
            return True
    except OSError:
        pass
    try:
        if candidate.parent.exists() and protected.parent.exists():
            if os.path.samefile(candidate.parent, protected.parent) and candidate.name == protected.name:
                return True
    except OSError:
        pass
    return False


def check_export_destination(path: str | Path, required_ext: str) -> Path:
    """Validate an export destination and protect PadRelay's live configs and backups."""
    p = Path(path)
    if p.suffix.lower() != required_ext.lower():
        raise LayoutError(f"choose a file name ending in {required_ext}")
    stem = p.stem.strip()
    if not stem or "/" in p.name or "\\" in p.name:
        raise LayoutError(f"choose a valid file name ending in {required_ext}")
    if p.is_symlink():
        raise LayoutError("refusing to overwrite a symbolic link")
    if p.exists() and not p.is_file():
        raise LayoutError("destination is not a regular file")

    cfg_dir = config_base_dir()
    protected_files = (
        live_profile_path(),
        Path(str(live_profile_path()) + ".tmp"),
        cfg_dir / "games.json",
    )
    for protected in protected_files:
        if _same_path_or_file(p, protected):
            raise LayoutError(
                "choose a different file so you do not overwrite PadRelay's active configuration"
            )

    for protected_dir in (cfg_dir / "games", cfg_dir / "backups"):
        try:
            cand_parent = Path(os.path.realpath(str(p.parent)))
            dir_real = Path(os.path.realpath(str(protected_dir)))
            if cand_parent == dir_real or dir_real in cand_parent.parents:
                raise LayoutError(
                    "choose a different folder outside PadRelay's internal profiles and backups directories"
                )
        except OSError:
            pass
    return p


def write_atomic_text(path: Path, text: str, mode: int = 0o644) -> None:
    """Write UTF-8 text atomically via a sibling temp file, preserving any existing file on failure."""
    parent = path.parent
    if not parent.exists():
        raise LayoutError(f"destination folder does not exist: {parent}")
    data = text.encode("utf-8")
    fd, tmp_name = tempfile.mkstemp(prefix=".padrelay-share-", suffix=".tmp", dir=str(parent))
    tmp_path = Path(tmp_name)
    try:
        try:
            os.fchmod(fd, mode)
        except (AttributeError, OSError):
            pass
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(str(tmp_path), str(path))
    except Exception as exc:
        try:
            tmp_path.unlink()
        except OSError:
            pass
        raise LayoutError(f"could not write file: {exc}") from exc


def import_layout_file(path: str | Path) -> ConversionResult:
    """Read and parse a local Linux `.conf`, Windows `.json`, or Steam `.vdf` layout file."""
    p = Path(path)
    ext = p.suffix.lower()
    if ext == ".conf":
        raw = read_bounded_local_file(p, MAX_CONF_BYTES)
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise LayoutError("profile file is not valid UTF-8 text") from exc
        profile = parse_conf_text(text)
        display = profile.name if profile.name and profile.name != "default" else p.stem
        return ConversionResult(
            profile=profile,
            title=sanitize_profile_name(display, fallback=p.stem or "Imported profile"),
            source_format="linux-conf",
        )
    if ext == ".json":
        raw = read_bounded_local_file(p, MAX_JSON_BYTES)
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise LayoutError("JSON layout file is not valid UTF-8 text") from exc
        return import_windows_json_text(text)
    if ext == ".vdf":
        raw = read_bounded_local_file(p, MAX_VDF_BYTES)
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise LayoutError("Steam VDF layout file is not valid UTF-8 text") from exc
        return import_steam_vdf_text(text)
    raise LayoutError("choose a Linux .conf profile, Windows PadRelay .json layout, or Steam .vdf layout")


def export_conf_file(profile: LinuxProfile, path: str | Path) -> Path:
    dest = check_export_destination(path, ".conf")
    text = serialize_conf_text(profile)
    write_atomic_text(dest, text, mode=0o644)
    return dest


def export_windows_json_file(
    profile: LinuxProfile,
    path: str | Path,
    title: Optional[str] = None,
) -> JsonExportResult:
    dest = check_export_destination(path, ".json")
    result = export_windows_json(profile, title=title)
    write_atomic_text(dest, result.text, mode=0o644)
    return result


# ---------------------------------------------------------------------------
# Personal named `.conf` presets under `$XDG_CONFIG_HOME/padrelay/layouts`
# ---------------------------------------------------------------------------

def preset_slug(name: str) -> str:
    """Validate a preset name and derive a safe filename slug."""
    if not isinstance(name, str):
        raise LayoutError("enter a preset name")
    raw = name.strip()
    if not raw:
        raise LayoutError("enter a preset name")
    if not is_safe_label(raw, max_len=64) or "/" in raw or "\\" in raw or ".." in raw:
        raise LayoutError("preset name contains unsupported characters")
    slug = re.sub(r"[^a-z0-9_-]+", "-", raw.lower()).strip("-_")
    if not slug:
        raise LayoutError("preset name must contain letters or numbers")
    return slug[:48].strip("-_") or "preset"


def list_presets(directory: Optional[Path] = None) -> List[PresetEntry]:
    """List saved `.conf` presets under `$XDG_CONFIG_HOME/padrelay/layouts`."""
    root = directory if directory is not None else layouts_dir()
    if not root.exists() or not root.is_dir() or root.is_symlink():
        return []

    entries: List[PresetEntry] = []
    try:
        candidates = sorted(root.iterdir(), key=lambda p: p.name.lower())
    except OSError:
        return []

    for child in candidates:
        if len(entries) >= MAX_PRESETS:
            break
        if child.suffix.lower() != ".conf" or child.is_symlink():
            continue
        try:
            st = child.stat()
            if not stat.S_ISREG(st.st_mode):
                continue
        except OSError:
            continue
        try:
            raw = read_bounded_local_file(child, MAX_CONF_BYTES)
            prof = parse_conf_text(raw.decode("utf-8"))
            label = prof.name if prof.name and prof.name != "default" else child.stem
            entries.append(PresetEntry(name=label, path=child, profile=prof))
        except (LayoutError, UnicodeDecodeError) as exc:
            entries.append(PresetEntry(name=child.stem, path=child, error=str(exc)))
    return entries


def save_preset(
    name: str,
    profile: LinuxProfile,
    directory: Optional[Path] = None,
) -> PresetEntry:
    """Save a clean `.conf` preset under `$XDG_CONFIG_HOME/padrelay/layouts`."""
    slug = preset_slug(name)
    display_name = sanitize_profile_name(name, fallback=slug, max_len=64)
    root = directory if directory is not None else layouts_dir()
    if root.is_symlink():
        raise LayoutError("layouts directory cannot be a symbolic link")
    try:
        root.mkdir(parents=True, exist_ok=True, mode=0o700)
    except OSError as exc:
        raise LayoutError(f"could not create presets folder: {exc}") from exc

    target = root / f"{slug}.conf"
    if target.parent.resolve() != root.resolve():
        raise LayoutError("invalid preset destination")
    if target.is_symlink():
        raise LayoutError("refusing to overwrite a symbolic link")
    if _same_path_or_file(target, live_profile_path()):
        raise LayoutError("preset path collides with active profile.conf")

    clean = profile.clone()
    clean.name = display_name
    clean.sanitize()
    text = serialize_conf_text(clean)
    write_atomic_text(target, text, mode=0o600)
    return PresetEntry(name=clean.name, path=target, profile=clean)


def delete_preset(path: Path, directory: Optional[Path] = None) -> None:
    """Delete a saved `.conf` preset strictly inside the presets directory."""
    root = (directory if directory is not None else layouts_dir()).resolve()
    p = Path(path)
    if p.suffix.lower() != ".conf" or p.is_symlink():
        raise LayoutError("refusing to delete non-preset file")
    if p.parent.resolve() != root:
        raise LayoutError("refusing to delete file outside presets folder")
    if _same_path_or_file(p, live_profile_path()):
        raise LayoutError("refusing to delete active profile.conf")
    try:
        p.unlink()
    except OSError as exc:
        raise LayoutError(f"could not delete preset: {exc}") from exc


# ---------------------------------------------------------------------------
# Human-readable layout summary for the preview pane
# ---------------------------------------------------------------------------

def _axis_summary_line(aid: str, ax: AxisConfig) -> str:
    if ax.target == "off":
        return "Off"
    parts = [AXIS_TARGET_LABELS.get(ax.target, ax.target)]
    if aid == "gyro":
        act = ax.activation or "always"
        act_lbl = "Always on" if act == "always" else f"Hold {BUTTON_SOURCE_LABELS.get(act, act)}"
        parts.append(act_lbl)
        parts.append(f"Sens {ax.sensitivity}%")
    else:
        parts.append(f"DZ {ax.deadzone}%")
        parts.append(f"Sens {ax.sensitivity}%")
        if ax.curve != "linear":
            parts.append(ax.curve.capitalize())
        if aid in ("left-trigger", "right-trigger"):
            if ax.soft_threshold > 0:
                parts.append(f"Soft {ax.soft_threshold}% / Full {ax.threshold}%")
            else:
                parts.append(f"Threshold {ax.threshold}%")
        elif ax.target in ("d-pad", "click-d-pad"):
            parts.append(f"Threshold {ax.threshold}%")
    invs = []
    if ax.invert_x:
        invs.append("X")
    if ax.invert_y:
        invs.append("Y")
    if invs:
        parts.append(f"Invert {'/'.join(invs)}")
    return "  ·  ".join(parts)


def summarize_profile(profile: LinuxProfile, defaults: LinuxProfile) -> Dict[str, Any]:
    """Compute summary statistics and structured preview rows against `defaults`."""
    remapped_buttons: List[Tuple[str, str]] = []
    for sid in BUTTON_SOURCE_ORDER:
        b = profile.buttons[sid]
        if b != defaults.buttons[sid]:
            remapped_buttons.append((BUTTON_SOURCE_LABELS[sid], b.describe()))

    custom_axes: List[Tuple[str, str]] = []
    all_axes: List[Tuple[str, str]] = []
    for aid in AXIS_SOURCE_ORDER:
        ax = profile.axes[aid]
        desc = _axis_summary_line(aid, ax)
        all_axes.append((AXIS_SOURCE_LABELS[aid], desc))
        if ax != defaults.axes[aid]:
            custom_axes.append((AXIS_SOURCE_LABELS[aid], desc))

    set_summaries: List[Dict[str, Any]] = []
    for aset in profile.sets:
        trig_lbl = BUTTON_SOURCE_LABELS.get(aset.trigger, aset.trigger)
        if aset.second:
            trig_lbl += f" + {BUTTON_SOURCE_LABELS.get(aset.second, aset.second)}"
        mode_lbl = "Toggle" if aset.toggle else "Hold"
        timing_lbl = f", {aset.hold_ms} ms" if aset.hold_ms > 0 else ""
        btn_rows = [
            (BUTTON_SOURCE_LABELS[sid], aset.buttons[sid].describe())
            for sid in BUTTON_SOURCE_ORDER
            if sid in aset.buttons
        ]
        ax_rows = [
            (AXIS_SOURCE_LABELS[aid], _axis_summary_line(aid, aset.axes[aid]))
            for aid in AXIS_SOURCE_ORDER
            if aid in aset.axes
        ]
        set_summaries.append({
            "name": aset.name,
            "header": f"{aset.name}  ({mode_lbl} {trig_lbl}{timing_lbl})",
            "buttons": btn_rows,
            "axes": ax_rows,
        })

    return {
        "rumble_scale": profile.rumble_scale,
        "remapped_buttons": remapped_buttons,
        "custom_axes": custom_axes,
        "all_axes": all_axes,
        "sets": set_summaries,
        "stats_line": (
            f"Rumble {profile.rumble_scale}%  ·  "
            f"{len(remapped_buttons)} remapped button{'s' if len(remapped_buttons) != 1 else ''}  ·  "
            f"{len(custom_axes)} custom {'axis' if len(custom_axes) == 1 else 'axes'}  ·  "
            f"{len(set_summaries)} action set{'s' if len(set_summaries) != 1 else ''}"
        ),
    }


def _safe_parse_or_default(text: str, fallback: Optional[LinuxProfile] = None) -> LinuxProfile:
    if text and text.strip():
        try:
            return parse_conf_text(text, base=fallback)
        except LayoutError:
            pass
    return fallback.clone() if fallback is not None else LinuxProfile.defaults()


# ---------------------------------------------------------------------------
# GTK3 Dialog Styling & Implementation
# ---------------------------------------------------------------------------

_DIALOG_CSS = b"""
.pr-share-dialog,
.pr-share-dialog > box {
    background-color: #101115;
    color: #f2f4f8;
}
.pr-share-header {
    background-color: #191a20;
    border-bottom: 1px solid #2b2d37;
    padding: 14px 18px;
}
.pr-share-card {
    background-color: #191a20;
    border: 1px solid #2b2d37;
    border-radius: 10px;
}
.pr-share-sidebar {
    padding: 12px;
}
.pr-share-preview-pane {
    padding: 14px 16px;
}
.pr-share-list,
.pr-share-list list {
    background-color: #101115;
    border: 1px solid #262832;
    border-radius: 8px;
}
.pr-share-list row {
    padding: 8px 10px;
    border-bottom: 1px solid #1d1f27;
}
.pr-share-list row:selected {
    background-color: rgba(255, 112, 95, 0.20);
    border-left: 3px solid #ff705f;
}
.pr-share-badge {
    font-size: 11px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 999px;
    background-color: #262832;
    color: #c7ccd8;
}
.pr-share-badge-accent {
    background-color: rgba(255, 112, 95, 0.22);
    color: #ff8e80;
}
.pr-share-badge-warn {
    background-color: rgba(255, 180, 84, 0.22);
    color: #ffc576;
}
.pr-share-badge-ok {
    background-color: rgba(87, 211, 155, 0.18);
    color: #6ce0ad;
}
.pr-share-warn-box {
    background-color: rgba(255, 180, 84, 0.10);
    border: 1px solid rgba(255, 180, 84, 0.40);
    border-radius: 8px;
    padding: 10px 12px;
}
.pr-share-ok-box {
    background-color: rgba(87, 211, 155, 0.08);
    border: 1px solid rgba(87, 211, 155, 0.30);
    border-radius: 8px;
    padding: 8px 12px;
}
.pr-share-textview,
.pr-share-textview text {
    background-color: #101115;
    color: #e9ecf4;
    font-size: 13px;
}
.pr-share-footer {
    background-color: #191a20;
    border-top: 1px solid #2b2d37;
    padding: 12px 18px;
}
"""

_CSS_INSTALLED = False


def _ensure_dialog_css() -> None:
    global _CSS_INSTALLED
    if _CSS_INSTALLED:
        return
    screen = Gdk.Screen.get_default()
    if screen is None:
        return
    provider = Gtk.CssProvider()
    provider.load_from_data(_DIALOG_CSS)
    Gtk.StyleContext.add_provider_for_screen(
        screen, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
    )
    _CSS_INSTALLED = True


@dataclass
class _CatalogItem:
    item_id: str
    title: str
    badge: str
    badge_style: str              # "" | "accent" | "warn" | "ok"
    result: Optional[ConversionResult] = None
    preset_path: Optional[Path] = None
    error: Optional[str] = None
    is_current: bool = False


class LayoutsDialog(Gtk.Dialog):
    """Modal GTK3 Layouts & Sharing dialog."""

    def __init__(
        self,
        parent: Optional[Gtk.Window],
        current_conf: str,
        defaults_conf: str,
        *,
        presets_directory: Optional[Path] = None,
        confirm_callback: Optional[Callable[[str, str, Sequence[str]], bool]] = None,
    ) -> None:
        super().__init__(
            title="PadRelay — Layouts & Sharing",
            transient_for=parent if isinstance(parent, Gtk.Window) else None,
            modal=True,
            destroy_with_parent=True,
        )
        _ensure_dialog_css()
        self.set_default_size(900, 610)
        self.set_border_width(0)
        self.get_style_context().add_class("pr-share-dialog")

        self._defaults_profile = _safe_parse_or_default(defaults_conf)
        self._current_profile = _safe_parse_or_default(current_conf, fallback=self._defaults_profile)
        self._presets_dir = presets_directory
        self._confirm_callback = confirm_callback

        self._imported_items: List[_CatalogItem] = []
        self._catalog: List[_CatalogItem] = []
        self._visible_items: List[_CatalogItem] = []
        self._selected: Optional[_CatalogItem] = None
        self.chosen_conf: Optional[str] = None

        self._build_ui()
        self._reload_catalog(select_id="current")

    def _build_ui(self) -> None:
        content = self.get_content_area()
        content.set_spacing(0)
        content.set_border_width(0)

        # ---- Top Header Strip ----
        header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        header.get_style_context().add_class("pr-share-header")

        title_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        title_lbl = Gtk.Label(label="Layouts & Sharing", xalign=0.0)
        title_lbl.get_style_context().add_class("title")
        sub_lbl = Gtk.Label(
            label="Import Linux .conf, Windows PadRelay .json, or Steam .vdf layouts locally",
            xalign=0.0,
        )
        sub_lbl.get_style_context().add_class("dim-label")
        title_box.pack_start(title_lbl, False, False, 0)
        title_box.pack_start(sub_lbl, False, False, 0)
        header.pack_start(title_box, True, True, 0)

        actions_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        actions_box.set_valign(Gtk.Align.CENTER)

        self.import_btn = Gtk.Button(label="Import File…")
        self.import_btn.connect("clicked", self._on_import_clicked)
        actions_box.pack_start(self.import_btn, False, False, 0)

        self.export_conf_btn = Gtk.Button(label="Export .conf…")
        self.export_conf_btn.connect("clicked", self._on_export_conf_clicked)
        actions_box.pack_start(self.export_conf_btn, False, False, 0)

        self.export_json_btn = Gtk.Button(label="Share layout (.json)…")
        self.export_json_btn.connect("clicked", self._on_export_json_clicked)
        actions_box.pack_start(self.export_json_btn, False, False, 0)

        header.pack_end(actions_box, False, False, 0)
        content.pack_start(header, False, False, 0)

        # ---- Main 2-column Body ----
        body = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=14)
        body.set_border_width(14)

        # Left Sidebar
        sidebar = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        sidebar.set_size_request(300, -1)
        sidebar.get_style_context().add_class("pr-share-card")
        sidebar.get_style_context().add_class("pr-share-sidebar")

        save_lbl = Gtk.Label(label="Save Preset (.conf)", xalign=0.0)
        save_lbl.get_style_context().add_class("dim-label")
        sidebar.pack_start(save_lbl, False, False, 0)

        save_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.preset_name_entry = Gtk.Entry()
        self.preset_name_entry.set_placeholder_text("New preset name…")
        self.preset_name_entry.set_max_length(64)
        self.preset_name_entry.connect("activate", self._on_save_preset_clicked)
        save_row.pack_start(self.preset_name_entry, True, True, 0)

        self.save_preset_btn = Gtk.Button(label="Save")
        self.save_preset_btn.connect("clicked", self._on_save_preset_clicked)
        save_row.pack_start(self.save_preset_btn, False, False, 0)
        sidebar.pack_start(save_row, False, False, 0)

        self.search_entry = Gtk.SearchEntry()
        self.search_entry.set_placeholder_text("Filter layouts & presets…")
        self.search_entry.connect("search-changed", self._on_filter_changed)
        sidebar.pack_start(self.search_entry, False, False, 0)

        list_scroll = Gtk.ScrolledWindow()
        list_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        list_scroll.set_shadow_type(Gtk.ShadowType.NONE)
        self.listbox = Gtk.ListBox()
        self.listbox.set_selection_mode(Gtk.SelectionMode.SINGLE)
        self.listbox.get_style_context().add_class("pr-share-list")
        self.listbox.connect("row-selected", self._on_row_selected)
        list_scroll.add(self.listbox)
        sidebar.pack_start(list_scroll, True, True, 0)

        sidebar_foot = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.preset_count_lbl = Gtk.Label(label="", xalign=0.0)
        self.preset_count_lbl.get_style_context().add_class("dim-label")
        sidebar_foot.pack_start(self.preset_count_lbl, True, True, 0)

        self.delete_preset_btn = Gtk.Button(label="Delete Preset")
        self.delete_preset_btn.set_sensitive(False)
        self.delete_preset_btn.connect("clicked", self._on_delete_preset_clicked)
        sidebar_foot.pack_end(self.delete_preset_btn, False, False, 0)
        sidebar.pack_end(sidebar_foot, False, False, 0)

        body.pack_start(sidebar, False, False, 0)

        # Right Preview Pane
        preview_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        preview_card.get_style_context().add_class("pr-share-card")
        preview_card.get_style_context().add_class("pr-share-preview-pane")

        preview_head = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.preview_title_lbl = Gtk.Label(label="", xalign=0.0)
        self.preview_title_lbl.get_style_context().add_class("title")
        self.preview_title_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        preview_head.pack_start(self.preview_title_lbl, True, True, 0)

        self.preview_format_badge = Gtk.Label(label="")
        self.preview_format_badge.get_style_context().add_class("pr-share-badge")
        self.preview_format_badge.set_valign(Gtk.Align.CENTER)
        preview_head.pack_end(self.preview_format_badge, False, False, 0)
        preview_card.pack_start(preview_head, False, False, 0)

        self.preview_stats_lbl = Gtk.Label(label="", xalign=0.0)
        self.preview_stats_lbl.get_style_context().add_class("dim-label")
        self.preview_stats_lbl.set_line_wrap(True)
        preview_card.pack_start(self.preview_stats_lbl, False, False, 0)

        # Compatibility / limitations banner
        self.compat_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        self.compat_title_lbl = Gtk.Label(label="", xalign=0.0)
        self.compat_title_lbl.set_line_wrap(True)
        self.compat_body_lbl = Gtk.Label(label="", xalign=0.0)
        self.compat_body_lbl.set_line_wrap(True)
        self.compat_body_lbl.set_selectable(True)
        self.compat_box.pack_start(self.compat_title_lbl, False, False, 0)
        self.compat_box.pack_start(self.compat_body_lbl, False, False, 0)
        preview_card.pack_start(self.compat_box, False, False, 0)

        # Preview text view
        text_scroll = Gtk.ScrolledWindow()
        text_scroll.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
        text_scroll.set_shadow_type(Gtk.ShadowType.NONE)
        self.preview_view = Gtk.TextView()
        self.preview_view.set_editable(False)
        self.preview_view.set_cursor_visible(False)
        self.preview_view.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        self.preview_view.set_left_margin(10)
        self.preview_view.set_right_margin(10)
        self.preview_view.set_top_margin(8)
        self.preview_view.set_bottom_margin(8)
        self.preview_view.get_style_context().add_class("pr-share-textview")

        buf = self.preview_view.get_buffer()
        buf.create_tag("heading", weight=Pango.Weight.BOLD, foreground="#ff8e80")
        buf.create_tag("key", weight=Pango.Weight.SEMIBOLD, foreground="#eceef4")
        buf.create_tag("dim", foreground="#9aa0ae")
        buf.create_tag("warn", foreground="#ffc576")

        text_scroll.add(self.preview_view)
        preview_card.pack_start(text_scroll, True, True, 0)

        body.pack_start(preview_card, True, True, 0)
        content.pack_start(body, True, True, 0)

        # ---- Footer ----
        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        footer.get_style_context().add_class("pr-share-footer")

        self.status_lbl = Gtk.Label(
            label="Local files only — your active profile.conf is never modified here.",
            xalign=0.0,
        )
        self.status_lbl.get_style_context().add_class("dim-label")
        self.status_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        footer.pack_start(self.status_lbl, True, True, 0)

        self.close_btn = Gtk.Button(label="Close")
        self.close_btn.connect("clicked", lambda *_: self.response(Gtk.ResponseType.CANCEL))
        footer.pack_end(self.close_btn, False, False, 0)

        self.use_btn = Gtk.Button(label="Use in Editor")
        self.use_btn.get_style_context().add_class("suggested-action")
        self.use_btn.set_sensitive(False)
        self.use_btn.connect("clicked", self._on_use_clicked)
        footer.pack_end(self.use_btn, False, False, 0)

        content.pack_end(footer, False, False, 0)
        self.show_all()
        self.compat_box.hide()

    # ---- Catalog management ----

    def _reload_catalog(self, select_id: Optional[str] = None) -> None:
        items: List[_CatalogItem] = [
            _CatalogItem(
                item_id="current",
                title=f"Current editor draft ({self._current_profile.name})",
                badge="CURRENT",
                badge_style="accent",
                result=ConversionResult(
                    profile=self._current_profile.clone(),
                    title=self._current_profile.name,
                    source_format="current",
                ),
                is_current=True,
            )
        ]

        items.extend(self._imported_items)

        presets = list_presets(self._presets_dir)
        for preset in presets:
            if preset.error is not None or preset.profile is None:
                items.append(
                    _CatalogItem(
                        item_id=f"preset:{preset.path}",
                        title=preset.name,
                        badge="ERROR",
                        badge_style="warn",
                        preset_path=preset.path,
                        error=preset.error or "unreadable preset",
                    )
                )
            else:
                items.append(
                    _CatalogItem(
                        item_id=f"preset:{preset.path}",
                        title=preset.name,
                        badge="PRESET",
                        badge_style="",
                        result=ConversionResult(
                            profile=preset.profile.clone(),
                            title=preset.name,
                            source_format="preset",
                        ),
                        preset_path=preset.path,
                    )
                )

        items.append(
            _CatalogItem(
                item_id="defaults",
                title="Xbox 360 defaults",
                badge="DEFAULTS",
                badge_style="ok",
                result=ConversionResult(
                    profile=self._defaults_profile.clone(),
                    title="Xbox 360 defaults",
                    source_format="defaults",
                ),
            )
        )

        self._catalog = items
        n_presets = len(presets)
        self.preset_count_lbl.set_text(
            f"{n_presets} saved preset{'s' if n_presets != 1 else ''}"
        )
        self._apply_filter(select_id=select_id)

    def _apply_filter(self, select_id: Optional[str] = None) -> None:
        query = self.search_entry.get_text().strip().lower()
        for child in self.listbox.get_children():
            self.listbox.remove(child)

        self._visible_items = []
        target_row: Optional[Gtk.ListBoxRow] = None

        for item in self._catalog:
            if query and query not in item.title.lower() and query not in item.badge.lower():
                continue
            self._visible_items.append(item)
            row = Gtk.ListBoxRow()
            row._catalog_item = item  # type: ignore[attr-defined]
            box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            lbl = Gtk.Label(label=item.title, xalign=0.0)
            lbl.set_ellipsize(Pango.EllipsizeMode.END)
            box.pack_start(lbl, True, True, 0)

            badge = Gtk.Label(label=item.badge)
            badge.get_style_context().add_class("pr-share-badge")
            if item.badge_style:
                badge.get_style_context().add_class(f"pr-share-badge-{item.badge_style}")
            box.pack_end(badge, False, False, 0)
            row.add(box)
            row.show_all()
            self.listbox.add(row)
            if select_id is not None and item.item_id == select_id:
                target_row = row

        if target_row is None:
            children = self.listbox.get_children()
            if children:
                target_row = children[0]
        if target_row is not None:
            self.listbox.select_row(target_row)
            self._update_preview(target_row._catalog_item)  # type: ignore[attr-defined]
        else:
            self._selected = None
            self._update_preview(None)

    def _on_filter_changed(self, *_args: Any) -> None:
        current_id = self._selected.item_id if self._selected else None
        self._apply_filter(select_id=current_id)

    def _on_row_selected(self, _listbox: Gtk.ListBox, row: Optional[Gtk.ListBoxRow]) -> None:
        item = getattr(row, "_catalog_item", None) if row is not None else None
        self._update_preview(item)

    # ---- Preview rendering ----

    def _update_preview(self, item: Optional[_CatalogItem]) -> None:
        self._selected = item
        buf = self.preview_view.get_buffer()
        buf.set_text("")

        self.delete_preset_btn.set_sensitive(bool(item and item.preset_path is not None))
        has_valid_profile = bool(item and item.result is not None)
        self.export_conf_btn.set_sensitive(has_valid_profile)
        self.export_json_btn.set_sensitive(has_valid_profile)
        self.use_btn.set_sensitive(bool(has_valid_profile and not item.is_current))

        for cls in ("pr-share-warn-box", "pr-share-ok-box"):
            self.compat_box.get_style_context().remove_class(cls)

        if item is None:
            self.preview_title_lbl.set_text("No matching layouts")
            self.preview_format_badge.set_text("")
            self.preview_stats_lbl.set_text("Clear the filter or click Import File… to open a layout.")
            self.compat_box.hide()
            return

        self.preview_title_lbl.set_text(item.title)

        if item.error is not None or item.result is None:
            self.preview_format_badge.set_text("UNREADABLE")
            self.preview_stats_lbl.set_text("This preset file could not be loaded.")
            self.compat_box.get_style_context().add_class("pr-share-warn-box")
            self.compat_title_lbl.set_text("Unable to load file")
            self.compat_body_lbl.set_text(item.error or "Unknown error")
            self.compat_box.show_all()
            return

        res = item.result
        fmt_labels = {
            "current": "Current Draft",
            "defaults": "Built-in Defaults",
            "preset": "Saved Preset (.conf)",
            "linux-conf": "Linux .conf Import",
            "windows-json": "Windows JSON → Linux .conf",
            "steam-vdf": "Steam VDF → Linux .conf",
        }
        self.preview_format_badge.set_text(fmt_labels.get(res.source_format, res.source_format))

        summary = summarize_profile(res.profile, self._defaults_profile)
        self.preview_stats_lbl.set_text(summary["stats_line"])

        # Compatibility banner
        if res.is_lossy:
            self.compat_box.get_style_context().add_class("pr-share-warn-box")
            self.compat_title_lbl.set_text(
                f"Conversion notes — {len(res.limitations)} limitation"
                f"{'s' if len(res.limitations) != 1 else ''} (confirmation required before applying)"
            )
            shown = res.limitations[:6]
            bullets = "\n".join(f"• {line}" for line in shown)
            if len(res.limitations) > 6:
                bullets += f"\n• …and {len(res.limitations) - 6} more (see full list below)"
            self.compat_body_lbl.set_text(bullets)
            self.compat_box.show_all()
        elif res.source_format in ("windows-json", "linux-conf", "steam-vdf"):
            self.compat_box.get_style_context().add_class("pr-share-ok-box")
            self.compat_title_lbl.set_text("Fully compatible — all features supported")
            self.compat_body_lbl.set_text("No controls or settings were dropped during import.")
            self.compat_box.show_all()
        else:
            # Show a non-blocking hint if Windows JSON export would be lossy
            win_check = export_windows_json(res.profile, title=res.title)
            if win_check.is_lossy:
                self.compat_box.get_style_context().add_class("pr-share-warn-box")
                self.compat_title_lbl.set_text(
                    "Note for Windows JSON export (Linux .conf export is lossless):"
                )
                self.compat_body_lbl.set_text("\n".join(f"• {x}" for x in win_check.limitations[:4]))
                self.compat_box.show_all()
            else:
                self.compat_box.hide()

        # Populate structured preview text
        def append(text: str, tag: Optional[str] = None) -> None:
            end_iter = buf.get_end_iter()
            if tag:
                buf.insert_with_tags_by_name(end_iter, text, tag)
            else:
                buf.insert(end_iter, text)

        if res.is_lossy:
            append("CONVERSION LIMITATIONS\n", "heading")
            for note in res.limitations:
                append(f"  • {note}\n", "warn")
            append("\n")

        append("GENERAL\n", "heading")
        append("  Profile name: ", "key")
        append(f"{res.profile.name}\n")
        append("  Rumble strength: ", "key")
        append(f"{res.profile.rumble_scale}%\n\n")

        append("REMAPPED BUTTONS\n", "heading")
        if summary["remapped_buttons"]:
            for src_lbl, desc in summary["remapped_buttons"]:
                append(f"  {src_lbl}: ", "key")
                append(f"{desc}\n")
        else:
            append("  All buttons match Xbox 360 defaults.\n", "dim")
        append("\n")

        append("AXES & GYRO\n", "heading")
        for ax_lbl, desc in summary["all_axes"]:
            append(f"  {ax_lbl}: ", "key")
            append(f"{desc}\n")
        append("\n")

        if summary["sets"]:
            append("ACTION SETS\n", "heading")
            for s in summary["sets"]:
                append(f"  {s['header']}\n", "key")
                if not s["buttons"] and not s["axes"]:
                    append("    (no overrides)\n", "dim")
                for src_lbl, desc in s["buttons"]:
                    append(f"    {src_lbl} → {desc}\n")
                for ax_lbl, desc in s["axes"]:
                    append(f"    {ax_lbl} → {desc}\n")
            append("\n")

        if res.source_notes:
            append("SOURCE NOTES (NOT SAVED IN .CONF)\n", "heading")
            for note in res.source_notes[:16]:
                append(f"  • {note}\n", "dim")

    # ---- Programmatic & UI actions ----

    def load_external_file(self, path: str | Path) -> bool:
        """Import a `.conf`, Windows `.json`, or Steam `.vdf` file into the preview list."""
        p = Path(path)
        try:
            res = import_layout_file(p)
        except LayoutError as exc:
            self._show_error("Unable to Import Layout", str(exc))
            self.status_lbl.set_text(f"Import failed: {exc}")
            return False

        item_id = f"import:{os.path.realpath(str(p))}"
        self._imported_items = [x for x in self._imported_items if x.item_id != item_id]
        if res.source_format == "steam-vdf":
            badge = "VDF · CONVERTED" if res.is_lossy else "IMPORT .VDF"
        elif res.source_format == "windows-json":
            badge = "JSON · LOSSY" if res.is_lossy else "IMPORT .JSON"
        else:
            badge = "IMPORT .CONF"
        badge_style = "warn" if res.is_lossy else "ok"
        self._imported_items.insert(
            0,
            _CatalogItem(
                item_id=item_id,
                title=f"{res.title} ({p.name})",
                badge=badge,
                badge_style=badge_style,
                result=res,
            ),
        )
        self._reload_catalog(select_id=item_id)
        if res.is_lossy:
            self.status_lbl.set_text(
                f"Previewing {p.name} — review {len(res.limitations)} conversion limitation(s) before applying."
            )
        else:
            self.status_lbl.set_text(
                f"Previewing {p.name} — click Use in Editor to load as a draft."
            )
        return True

    def save_current_as_preset(self, name: str) -> bool:
        """Save the currently previewed layout as a named `.conf` preset."""
        try:
            slug = preset_slug(name)
        except LayoutError as exc:
            self._show_error("Unable to Save Preset", str(exc))
            self.status_lbl.set_text(f"Preset save failed: {exc}")
            return False

        root = self._presets_dir if self._presets_dir is not None else layouts_dir()
        existing = root / f"{slug}.conf"
        if existing.exists():
            confirmed = self._confirm_lossy(
                "Overwrite Saved Preset?",
                f"A preset named '{slug}.conf' already exists in your local layouts folder. Replace it?",
                [],
                proceed_label="Overwrite Preset",
            )
            if not confirmed:
                self.status_lbl.set_text("Preset save cancelled.")
                return False

        source_profile = (
            self._selected.result.profile
            if (self._selected and self._selected.result is not None)
            else self._current_profile
        )
        try:
            entry = save_preset(name, source_profile, directory=self._presets_dir)
        except LayoutError as exc:
            self._show_error("Unable to Save Preset", str(exc))
            self.status_lbl.set_text(f"Preset save failed: {exc}")
            return False

        self.preset_name_entry.set_text("")
        self._reload_catalog(select_id=f"preset:{entry.path}")
        self.status_lbl.set_text(f"Saved preset '{entry.name}' to your local layouts folder.")
        return True

    def export_selected_conf(self, dest_path: str | Path) -> bool:
        """Export the selected layout as a clean Linux `.conf`."""
        if not self._selected or self._selected.result is None:
            return False
        try:
            dest = export_conf_file(self._selected.result.profile, dest_path)
        except LayoutError as exc:
            self._show_error("Unable to Export .conf", str(exc))
            self.status_lbl.set_text(f"Export failed: {exc}")
            return False
        self.status_lbl.set_text(f"Exported Linux profile to {dest.name}.")
        return True

    def export_selected_windows_json(self, dest_path: str | Path) -> bool:
        """Export the selected layout as Windows PadRelay JSON, confirming if lossy."""
        if not self._selected or self._selected.result is None:
            return False
        res = self._selected.result
        try:
            check_export_destination(dest_path, ".json")
            converted = export_windows_json(res.profile, title=res.title)
        except LayoutError as exc:
            self._show_error("Unable to Export Windows JSON", str(exc))
            self.status_lbl.set_text(f"Export failed: {exc}")
            return False

        if converted.is_lossy:
            confirmed = self._confirm_lossy(
                "Confirm Lossy Export to Windows JSON",
                "Some Linux-only details will be adjusted or omitted in the Windows JSON export:",
                converted.limitations,
                proceed_label="Export JSON Anyway",
            )
            if not confirmed:
                self.status_lbl.set_text("Windows JSON export cancelled.")
                return False

        try:
            dest = check_export_destination(dest_path, ".json")
            write_atomic_text(dest, converted.text, mode=0o644)
        except LayoutError as exc:
            self._show_error("Unable to Export Windows JSON", str(exc))
            self.status_lbl.set_text(f"Export failed: {exc}")
            return False
        self.status_lbl.set_text(f"Exported Windows PadRelay layout to {dest.name}.")
        return True

    def apply_selected(self) -> bool:
        """Prepare the selected layout as the returned Linux `.conf` draft (confirming if lossy)."""
        if not self._selected or self._selected.result is None or self._selected.is_current:
            return False
        res = self._selected.result
        if res.is_lossy:
            confirmed = self._confirm_lossy(
                "Confirm Layout Conversion",
                f"'{res.title}' includes converted or omitted settings. "
                "Review the notes below before loading into the editor draft:",
                res.limitations,
                proceed_label="Load Converted Draft",
            )
            if not confirmed:
                self.status_lbl.set_text("Import cancelled — your current draft was not changed.")
                return False

        self.chosen_conf = serialize_conf_text(res.profile)
        self.response(Gtk.ResponseType.APPLY)
        return True

    # ---- GTK signal handlers ----

    def _on_import_clicked(self, *_args: Any) -> None:
        chooser = Gtk.FileChooserDialog(
            title="Import PadRelay or Steam Layout",
            parent=self,
            action=Gtk.FileChooserAction.OPEN,
        )
        chooser.add_buttons(
            "Cancel", Gtk.ResponseType.CANCEL,
            "Open", Gtk.ResponseType.ACCEPT,
        )
        flt_all = Gtk.FileFilter()
        flt_all.set_name("Supported Layouts (*.conf, *.json, *.vdf)")
        flt_all.add_pattern("*.conf")
        flt_all.add_pattern("*.json")
        flt_all.add_pattern("*.vdf")
        chooser.add_filter(flt_all)

        flt_conf = Gtk.FileFilter()
        flt_conf.set_name("Linux PadRelay Profile (*.conf)")
        flt_conf.add_pattern("*.conf")
        chooser.add_filter(flt_conf)

        flt_json = Gtk.FileFilter()
        flt_json.set_name("Windows PadRelay Layout (*.json)")
        flt_json.add_pattern("*.json")
        chooser.add_filter(flt_json)

        flt_vdf = Gtk.FileFilter()
        flt_vdf.set_name("Steam Controller Layout (*.vdf)")
        flt_vdf.add_pattern("*.vdf")
        chooser.add_filter(flt_vdf)

        try:
            if chooser.run() == Gtk.ResponseType.ACCEPT:
                filename = chooser.get_filename()
                if filename:
                    self.load_external_file(filename)
        finally:
            chooser.destroy()

    def _on_export_conf_clicked(self, *_args: Any) -> None:
        if not self._selected or self._selected.result is None:
            return
        chooser = Gtk.FileChooserDialog(
            title="Export Linux Profile (.conf)",
            parent=self,
            action=Gtk.FileChooserAction.SAVE,
        )
        chooser.set_do_overwrite_confirmation(True)
        chooser.add_buttons(
            "Cancel", Gtk.ResponseType.CANCEL,
            "Export", Gtk.ResponseType.ACCEPT,
        )
        chooser.set_current_name(safe_export_filename(self._selected.result.title, ".conf"))
        flt = Gtk.FileFilter()
        flt.set_name("Linux PadRelay Profile (*.conf)")
        flt.add_pattern("*.conf")
        chooser.add_filter(flt)
        try:
            if chooser.run() == Gtk.ResponseType.ACCEPT:
                filename = chooser.get_filename()
                if filename:
                    if not filename.lower().endswith(".conf"):
                        filename += ".conf"
                    self.export_selected_conf(filename)
        finally:
            chooser.destroy()

    def _on_export_json_clicked(self, *_args: Any) -> None:
        if not self._selected or self._selected.result is None:
            return
        res = self._selected.result
        chooser = Gtk.FileChooserDialog(
            title="Export Compatible Windows PadRelay Layout (.json)",
            parent=self,
            action=Gtk.FileChooserAction.SAVE,
        )
        chooser.set_do_overwrite_confirmation(True)
        chooser.add_buttons(
            "Cancel", Gtk.ResponseType.CANCEL,
            "Export", Gtk.ResponseType.ACCEPT,
        )
        chooser.set_current_name(safe_export_filename(res.title, ".json"))
        flt = Gtk.FileFilter()
        flt.set_name("Windows PadRelay Layout (*.json)")
        flt.add_pattern("*.json")
        chooser.add_filter(flt)
        try:
            if chooser.run() == Gtk.ResponseType.ACCEPT:
                filename = chooser.get_filename()
                if filename:
                    if not filename.lower().endswith(".json"):
                        filename += ".json"
                    self.export_selected_windows_json(filename)
        finally:
            chooser.destroy()

    def _on_save_preset_clicked(self, *_args: Any) -> None:
        name = self.preset_name_entry.get_text().strip()
        if not name:
            self.status_lbl.set_text("Enter a name before saving a preset.")
            self.preset_name_entry.grab_focus()
            return
        self.save_current_as_preset(name)

    def _on_delete_preset_clicked(self, *_args: Any) -> None:
        if not self._selected or self._selected.preset_path is None:
            return
        confirmed = self._confirm_lossy(
            "Delete Saved Preset?",
            f"Remove local preset '{self._selected.title}' from your layouts folder?",
            [],
            proceed_label="Delete Preset",
        )
        if not confirmed:
            return
        try:
            delete_preset(self._selected.preset_path, directory=self._presets_dir)
        except LayoutError as exc:
            self._show_error("Unable to Delete Preset", str(exc))
            return
        self._reload_catalog(select_id="current")
        self.status_lbl.set_text("Preset deleted.")

    def _on_use_clicked(self, *_args: Any) -> None:
        self.apply_selected()

    # ---- Confirmation & error dialogs ----

    def _confirm_lossy(
        self,
        title: str,
        summary: str,
        limitations: Sequence[str],
        *,
        proceed_label: str = "Continue",
    ) -> bool:
        if self._confirm_callback is not None:
            return bool(self._confirm_callback(title, summary, list(limitations)))

        dlg = Gtk.Dialog(
            title=title,
            transient_for=self,
            modal=True,
            destroy_with_parent=True,
        )
        dlg.set_default_size(520, 320 if limitations else 160)
        dlg.get_style_context().add_class("pr-share-dialog")

        area = dlg.get_content_area()
        area.set_border_width(16)
        area.set_spacing(10)

        head = Gtk.Label(label=title, xalign=0.0)
        head.get_style_context().add_class("title")
        area.pack_start(head, False, False, 0)

        body = Gtk.Label(label=summary, xalign=0.0)
        body.set_line_wrap(True)
        body.get_style_context().add_class("dim-label")
        area.pack_start(body, False, False, 0)

        if limitations:
            scroll = Gtk.ScrolledWindow()
            scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
            scroll.set_min_content_height(140)
            tv = Gtk.TextView()
            tv.set_editable(False)
            tv.set_cursor_visible(False)
            tv.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
            tv.set_left_margin(8)
            tv.set_right_margin(8)
            tv.set_top_margin(6)
            tv.set_bottom_margin(6)
            tv.get_style_context().add_class("pr-share-textview")
            tv.get_buffer().set_text("\n".join(f"• {item}" for item in limitations))
            scroll.add(tv)
            area.pack_start(scroll, True, True, 0)

        dlg.add_button("Cancel", Gtk.ResponseType.CANCEL)
        ok_btn = dlg.add_button(proceed_label, Gtk.ResponseType.OK)
        ok_btn.get_style_context().add_class("suggested-action")
        dlg.show_all()
        try:
            return dlg.run() == Gtk.ResponseType.OK
        finally:
            dlg.destroy()

    def _show_error(self, title: str, message: str) -> None:
        if self._confirm_callback is not None:
            # Headless test mode: avoid blocking modal message loops.
            return
        dlg = Gtk.MessageDialog(
            transient_for=self,
            modal=True,
            message_type=Gtk.MessageType.ERROR,
            buttons=Gtk.ButtonsType.OK,
            text=title,
        )
        dlg.format_secondary_text(message)
        try:
            dlg.run()
        finally:
            dlg.destroy()


def choose_layout(
    parent: Optional[Gtk.Window],
    current: str,
    defaults: str,
) -> Optional[str]:
    """Open the modal Layouts & Sharing dialog.

    Args:
        parent: Parent Gtk.Window (may be None in standalone/headless invocations).
        current: Normalized Linux `.conf` text for the active editor draft (as from `padrelay show`).
        defaults: Normalized Linux `.conf` text for Xbox 360 defaults.

    Returns:
        Normalized Linux `.conf` draft text if the user chose/imported a layout to load
        into the editor, or `None` if closed/cancelled. Never saves to live `profile.conf`.
    """
    dialog = LayoutsDialog(parent, current, defaults)
    try:
        response = dialog.run()
        if response == Gtk.ResponseType.APPLY:
            return dialog.chosen_conf
        return None
    finally:
        dialog.destroy()

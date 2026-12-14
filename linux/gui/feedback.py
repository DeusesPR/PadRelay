"""Linux GTK3 feedback, haptic presets, custom WAV cues, and branded alerts.

Provides ``Feedback(parent, config_dir, icon_path, rumble)`` with Windows
PadRelay standalone parity:
- Modal ``.configure(game_id, layers)`` editor for per-profile game rumble
  scale (synced via ``parent.draft.data['general']['rumble_scale']`` and
  ``parent.changed()``), global low-battery alert threshold, and per-action-set
  screen pop-up corner, haptic presets, strength, pulse length, motor balance,
  and custom WAV / built-in chime audio cues.
- Runtime ``.update(player, game_id, layer, battery, testing=False)`` handler
  with silent initial baseline snapshot, destination-following set transitions,
  low-battery hysteresis during gameplay, ``.reset()`` between sessions, and
  clean ``.close()`` shutdown.
- HiDPI Cairo-rendered PadRelay non-focus click-through X11 overlay with
  automatic Wayland desktop notification fallback via ``Gio.DBusConnection``
  (``org.freedesktop.Notifications``).
"""

from __future__ import annotations

from dataclasses import dataclass
import errno
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import tempfile
import threading
from typing import Any, Callable, Mapping, Sequence

import cairo
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
gi.require_version("Gio", "2.0")
gi.require_version("Gtk", "3.0")
gi.require_version("Pango", "1.0")
gi.require_version("PangoCairo", "1.0")

from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, Pango, PangoCairo  # noqa: E402


# ---------------------------------------------------------------------------
# Constants & Windows-parity haptic / audio / overlay tables
# ---------------------------------------------------------------------------

BUILTIN_SOUND = "chime"
MAX_FEEDBACK_BYTES = 3 << 20        # 3 MiB max custom WAV file size
MAX_CONFIG_BYTES = 1 << 20          # 1 MiB max feedback.json size
MAX_WAV_SECONDS = 3                 # 3.0s max WAV duration
MIN_WAV_RATE = 8000
MAX_WAV_RATE = 96000

SET_NOTICE_DURATION_MS = 2000
BATTERY_NOTICE_DURATION_MS = 4000

NOTICE_CORNERS: tuple[str, ...] = (
    "Top right",
    "Top left",
    "Bottom right",
    "Bottom left",
    "Off",
)
NOTICE_OFF = 4

# 0 represents the standard 120 ms pulse (matches standalone/feedback_windows.go).
PULSE_LENGTHS: tuple[int, ...] = (0, 60, 220)
PULSE_LENGTH_LABELS: tuple[str, ...] = ("Standard", "Short", "Long")

PULSE_STRENGTHS: tuple[int, ...] = (0, 25, 50, 85)
PULSE_STRENGTH_LABELS: tuple[str, ...] = ("Off", "Light", "Medium", "Strong")

BATTERY_THRESHOLDS: tuple[int, ...] = tuple(range(0, 55, 5))

_EXTENSIBLE_SUBFORMAT_TAIL = b"\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71"

# PadRelay dark palette tokens (aligned with standalone/editor_style_windows.go & theme.css)
DARK_BG = "#17181e"
SURFACE_BG = "#23252d"
CARD_BG = "#1b1c23"
ACCENT_COLOR = "#ff705f"
OVERLAY_FRAME_RGB = (22 / 255.0, 23 / 255.0, 28 / 255.0)
OVERLAY_BORDER_RGB = (55 / 255.0, 58 / 255.0, 69 / 255.0)
OVERLAY_TEXT_RGB = (246 / 255.0, 247 / 255.0, 251 / 255.0)
OVERLAY_SECONDARY_RGB = (179 / 255.0, 184 / 255.0, 200 / 255.0)
OVERLAY_LIVE_RGB = (104 / 255.0, 231 / 255.0, 188 / 255.0)
OVERLAY_RESTORED_RGB = (255 / 255.0, 143 / 255.0, 127 / 255.0)

_SCOPED_FEEDBACK_CSS = f"""
.padrelay-feedback-dialog {{
    background-color: {DARK_BG};
    color: #f6f7fa;
}}
.padrelay-feedback-dialog .padrelay-fb-header {{
    padding: 14px 20px 12px 20px;
    background-color: #131419;
    border-bottom: 1px solid #30323a;
}}
.padrelay-feedback-dialog .padrelay-fb-title {{
    font-size: 18px;
    font-weight: 700;
    color: #f6f7fa;
}}
.padrelay-feedback-dialog .padrelay-fb-subtitle {{
    font-size: 13px;
    font-weight: 600;
    color: #b8bdcc;
}}
.padrelay-feedback-dialog .padrelay-fb-section {{
    background-color: {CARD_BG};
    border: 1px solid #2e303a;
    border-radius: 10px;
    padding: 14px 16px;
}}
.padrelay-feedback-dialog .padrelay-fb-heading {{
    font-size: 14px;
    font-weight: 700;
    color: #f6f7fa;
}}
.padrelay-feedback-dialog .padrelay-fb-dim {{
    font-size: 12.5px;
    color: #b8bdcc;
}}
.padrelay-feedback-dialog .padrelay-fb-status {{
    font-size: 12.5px;
    color: #b8bdcc;
}}
.padrelay-feedback-dialog .padrelay-fb-footer {{
    padding: 10px 20px 14px 20px;
    border-top: 1px solid #30323a;
    background-color: {DARK_BG};
}}
.padrelay-feedback-dialog button,
.padrelay-feedback-dialog combobox button {{
    background-color: {SURFACE_BG};
    color: #f6f7fa;
    border: 1px solid #373944;
    border-radius: 8px;
    padding: 6px 12px;
    min-height: 22px;
    box-shadow: none;
}}
.padrelay-feedback-dialog button:hover,
.padrelay-feedback-dialog combobox button:hover {{
    background-color: #333744;
}}
.padrelay-feedback-dialog button:disabled,
.padrelay-feedback-dialog combobox button:disabled {{
    color: #7e8392;
    background-color: #1e2027;
    border-color: #2a2c34;
}}
.padrelay-feedback-dialog button.suggested-action {{
    background-color: {ACCENT_COLOR};
    border-color: {ACCENT_COLOR};
    color: #210d09;
    font-weight: 700;
    padding: 6px 16px;
}}
.padrelay-feedback-dialog button.suggested-action label {{
    color: #210d09;
    font-weight: 700;
}}
.padrelay-feedback-dialog button.suggested-action:hover {{
    background-color: #ff8b7b;
}}
.padrelay-feedback-dialog scale highlight {{
    background-color: {ACCENT_COLOR};
    border-color: {ACCENT_COLOR};
}}
.padrelay-feedback-dialog scale trough {{
    background-color: #373a45;
    min-height: 5px;
}}
"""


@dataclass(frozen=True)
class HapticBalance:
    name: str
    on_low: int
    on_high: int
    off_low: int
    off_high: int


HAPTIC_BALANCES: tuple[HapticBalance, ...] = (
    HapticBalance("Auto (on / off)", 50, 100, 100, 50),
    HapticBalance("Even (both)", 100, 100, 100, 100),
    HapticBalance("Left only (heavy)", 100, 0, 100, 0),
    HapticBalance("More left", 100, 40, 100, 40),
    HapticBalance("More right", 40, 100, 40, 100),
    HapticBalance("Right only (crisp)", 0, 100, 0, 100),
)


@dataclass(frozen=True)
class HapticPreset:
    name: str
    strength: int
    balance: int
    pulse_ms: int


HAPTIC_PRESETS: tuple[HapticPreset, ...] = (
    HapticPreset("Off", 0, 0, 0),
    HapticPreset("Subtle tap", 1, 5, 60),
    HapticPreset("Crisp click", 2, 5, 60),
    HapticPreset("Balanced (on / off)", 2, 0, 0),
    HapticPreset("Heavy thump", 3, 2, 0),
    HapticPreset("Strong pulse", 3, 1, 220),
)


class FeedbackAudioError(ValueError):
    """Raised when a user-selected sound file is invalid, unsafe, or missing."""


ERR_FEEDBACK_FILE = "Choose a local WAV file stored on this PC, up to 3 MB. Symlinks and special files won't work."
ERR_FEEDBACK_FORMAT = "Choose a mono or stereo PCM WAV file recorded at 8–96 kHz."
ERR_FEEDBACK_LENGTH = "Choose a WAV sound no longer than 3 seconds."
ERR_FEEDBACK_MISSING = "This sound is missing or damaged. Choose it again or use the built-in chime."
ERR_FEEDBACK_STORE = "PadRelay couldn't save the sound. Check that your configuration folder is local and writable."


# ---------------------------------------------------------------------------
# Pure haptic encoding, WAV sanitization, and chime synthesis helpers
# ---------------------------------------------------------------------------

def decode_vibration(value: int) -> tuple[int, int, bool]:
    """Decode ``balance * 10 + strength`` into ``(strength_idx, balance_idx, valid)``."""
    if not isinstance(value, int) or isinstance(value, bool):
        return 0, 0, False
    if value == 0:
        return 0, 0, True
    if value < 0:
        return 0, 0, False
    strength, balance = value % 10, value // 10
    if strength < 1 or strength >= len(PULSE_STRENGTHS) or balance < 0 or balance >= len(HAPTIC_BALANCES):
        return 0, 0, False
    return strength, balance, True


def encode_vibration(strength: int, balance: int) -> int:
    """Encode ``strength`` (0..3) and ``balance`` (0..5) into a single integer."""
    if strength <= 0:
        return 0
    if balance < 0 or balance >= len(HAPTIC_BALANCES):
        balance = 0
    if strength >= len(PULSE_STRENGTHS):
        strength = len(PULSE_STRENGTHS) - 1
    return balance * 10 + strength


def match_haptic_preset(vibration: int, pulse_ms: int) -> int:
    """Return index into ``HAPTIC_PRESETS`` (0..5), or -1 if Custom."""
    strength, balance, ok = decode_vibration(vibration)
    if not ok or strength == 0:
        return 0
    for idx, preset in enumerate(HAPTIC_PRESETS[1:], start=1):
        if preset.strength == strength and preset.balance == balance and preset.pulse_ms == pulse_ms:
            return idx
    return -1


def valid_feedback_sound(sound_id: str) -> bool:
    """Validate a custom sound reference (empty or 64-char lowercase SHA-256 hex)."""
    if not isinstance(sound_id, str):
        return False
    if sound_id == "":
        return True
    if len(sound_id) != 64:
        return False
    return all(("0" <= ch <= "9") or ("a" <= ch <= "f") for ch in sound_id)


def normalize_layer_key(layer: str | None) -> str:
    """Normalize a layer identifier; Base controls map to ``''``."""
    if not isinstance(layer, str):
        return ""
    cleaned = " ".join(layer.strip().split())
    if cleaned.lower() in ("", "base", "base controls"):
        return ""
    return cleaned.lower()


def format_layer_label(layer: str | None) -> str:
    """Format a human-readable display name for a layer."""
    if not isinstance(layer, str):
        return "Base controls"
    cleaned = "".join(ch for ch in layer.strip() if ord(ch) >= 0x20 and ord(ch) != 0x7F)
    cleaned = " ".join(cleaned.split())
    if cleaned.lower() in ("", "base", "base controls"):
        return "Base controls"
    if any(ch.isupper() for ch in cleaned):
        return cleaned[:64]
    return cleaned.capitalize()[:64]


def normalize_game_key(game_id: str | None) -> str:
    """Normalize a game identifier; empty/default maps to ``''``."""
    if not isinstance(game_id, str):
        return ""
    cleaned = game_id.strip()
    if not cleaned or cleaned.lower() == "default":
        return ""
    return cleaned[:64]


@dataclass
class LayerFeedbackConfig:
    notice: int = 0
    vibration: int = 0
    pulse_ms: int = 0
    on_sound: str = ""
    off_sound: str = ""

    def clone(self) -> LayerFeedbackConfig:
        return LayerFeedbackConfig(
            notice=self.notice,
            vibration=self.vibration,
            pulse_ms=self.pulse_ms,
            on_sound=self.on_sound,
            off_sound=self.off_sound,
        )

    def sanitize(self) -> LayerFeedbackConfig:
        if not isinstance(self.notice, int) or isinstance(self.notice, bool) or not (0 <= self.notice <= 4):
            self.notice = 0
        _, _, vib_ok = decode_vibration(self.vibration)
        if not vib_ok:
            self.vibration = 0
        if not isinstance(self.pulse_ms, int) or isinstance(self.pulse_ms, bool) or self.pulse_ms not in PULSE_LENGTHS:
            self.pulse_ms = 0
        if self.vibration == 0:
            self.pulse_ms = 0
        for attr in ("on_sound", "off_sound"):
            val = getattr(self, attr)
            if not isinstance(val, str) or (val != BUILTIN_SOUND and not valid_feedback_sound(val)):
                setattr(self, attr, "")
        return self

    def is_default(self) -> bool:
        return (
            self.notice == 0
            and self.vibration == 0
            and self.pulse_ms == 0
            and self.on_sound == ""
            and self.off_sound == ""
        )

    def summary(self) -> str:
        effects: list[str] = []
        if self.notice != NOTICE_OFF:
            effects.append("Pop-up")
        if self.on_sound or self.off_sound:
            effects.append("Sound")
        if self.vibration != 0:
            effects.append("Vibration")
        return " + ".join(effects) if effects else "Off"

    def to_dict(self) -> dict[str, Any]:
        return {
            "notice": self.notice,
            "vibration": self.vibration,
            "pulse_ms": self.pulse_ms,
            "on_sound": self.on_sound,
            "off_sound": self.off_sound,
        }

    @classmethod
    def from_dict(cls, raw: Any) -> LayerFeedbackConfig:
        if not isinstance(raw, Mapping):
            return cls()
        cfg = cls(
            notice=raw.get("notice", 0),
            vibration=raw.get("vibration", 0),
            pulse_ms=raw.get("pulse_ms", 0),
            on_sound=raw.get("on_sound", ""),
            off_sound=raw.get("off_sound", ""),
        )
        return cfg.sanitize()


@dataclass(frozen=True)
class NoticeInfo:
    text: str
    corner: int
    state: str  # "active" | "restored" | "battery"


def battery_notice(percent: int) -> NoticeInfo:
    return NoticeInfo(text=f"{int(percent)}% remaining", corner=0, state="battery")


@dataclass(frozen=True)
class SwitchCue:
    notice: NoticeInfo
    sound: str          # "" = off, "chime" = built-in chime, or 64-char sha256 hex
    strength_pct: int   # 0, 25, 50, 85
    balance: int        # 0..5
    duration_ms: int    # 60, 120, 220

    @property
    def enabled(self) -> bool:
        return self.notice.state == "active"

    @property
    def audio_id(self) -> str:
        return "" if self.sound == BUILTIN_SOUND else self.sound

    def motors(self) -> tuple[int, int]:
        """Compute ``(low, high)`` motor intensities in ``0..65535``."""
        if self.strength_pct <= 0:
            return 0, 0
        bal = HAPTIC_BALANCES[self.balance] if 0 <= self.balance < len(HAPTIC_BALANCES) else HAPTIC_BALANCES[0]
        if self.enabled:
            low_pct, high_pct = bal.on_low, bal.on_high
        else:
            low_pct, high_pct = bal.off_low, bal.off_high
        power = (65535 * self.strength_pct) // 100
        return (power * low_pct) // 100, (power * high_pct) // 100


def build_layer_cue(cfg: LayerFeedbackConfig, display_name: str, enabled: bool) -> SwitchCue:
    label = display_name if enabled else "Base controls"
    sound = cfg.on_sound if enabled else cfg.off_sound
    state = "active" if enabled else "restored"
    ms = cfg.pulse_ms if cfg.pulse_ms in (60, 220) else 120
    strength_idx, balance_idx, ok = decode_vibration(cfg.vibration)
    if not ok:
        strength_idx, balance_idx = 0, 0
    return SwitchCue(
        notice=NoticeInfo(text=label, corner=cfg.notice, state=state),
        sound=sound,
        strength_pct=PULSE_STRENGTHS[strength_idx],
        balance=balance_idx,
        duration_ms=ms,
    )


def new_feedback_wav(rate: int, channels: int, frames: int) -> bytearray:
    """Allocate a canonical 44-byte RIFF/WAVE 16-bit PCM buffer."""
    data_size = 2 * channels * frames
    buf = bytearray(44 + data_size)
    struct.pack_into(
        "<4sI4s4sIHHIIHH4sI",
        buf,
        0,
        b"RIFF",
        36 + data_size,
        b"WAVE",
        b"fmt ",
        16,
        1,
        channels,
        rate,
        rate * 2 * channels,
        2 * channels,
        16,
        b"data",
        data_size,
    )
    return buf


def clean_feedback_wav(raw: bytes | bytearray | memoryview) -> bytes:
    """Validate and repack untrusted WAV bytes into canonical 16-bit PCM WAV.

    Strips arbitrary metadata/JUNK chunks and converts 8/16/24/32-bit PCM or
    32-bit IEEE float (including WAVE_FORMAT_EXTENSIBLE) to clean 16-bit PCM.
    """
    if not isinstance(raw, (bytes, bytearray, memoryview)):
        raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
    data_bytes = bytes(raw)
    total = len(data_bytes)
    if total < 44 or total > MAX_FEEDBACK_BYTES:
        raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
    riff_magic, riff_size, wave_magic = struct.unpack_from("<4sI4s", data_bytes, 0)
    if riff_magic != b"RIFF" or riff_size != total - 8 or wave_magic != b"WAVE":
        raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)

    fmt_chunk: bytes | None = None
    pcm_chunk: bytes | None = None
    pos = 12
    while pos < total:
        if total - pos < 8:
            raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
        chunk_id, chunk_len = struct.unpack_from("<4sI", data_bytes, pos)
        pos += 8
        if chunk_len > total - pos:
            raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
        payload = data_bytes[pos : pos + chunk_len]
        if chunk_id == b"fmt ":
            if fmt_chunk is not None:
                raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
            fmt_chunk = payload
        elif chunk_id == b"data":
            if pcm_chunk is not None:
                raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
            pcm_chunk = payload
        pos += chunk_len
        if chunk_len % 2 == 1 and pos < total:
            pos += 1

    if fmt_chunk is None or len(fmt_chunk) < 16 or not pcm_chunk:
        raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)

    code, channels, rate, byte_rate, block_align, bits = struct.unpack_from("<HHIIHH", fmt_chunk, 0)
    if code == 0xFFFE and len(fmt_chunk) >= 40:
        cb_size = struct.unpack_from("<H", fmt_chunk, 16)[0]
        if cb_size >= 22 and cb_size <= len(fmt_chunk) - 18 and fmt_chunk[28:40] == _EXTENSIBLE_SUBFORMAT_TAIL:
            sub_code, sub_zero = struct.unpack_from("<HH", fmt_chunk, 24)
            if sub_zero == 0:
                code = sub_code

    align = channels * (bits // 8)
    if (
        (code != 1 and not (code == 3 and bits == 32))
        or channels not in (1, 2)
        or rate < MIN_WAV_RATE
        or rate > MAX_WAV_RATE
        or bits not in (8, 16, 24, 32)
        or block_align != align
        or byte_rate != rate * align
        or len(pcm_chunk) % align != 0
    ):
        raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)

    frames = len(pcm_chunk) // align
    if frames <= 0:
        raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
    if frames > MAX_WAV_SECONDS * rate:
        raise FeedbackAudioError(ERR_FEEDBACK_LENGTH)

    if code == 1 and bits == 16 and total == 44 + len(pcm_chunk) and data_bytes[12:16] == b"fmt ":
        return data_bytes

    out = new_feedback_wav(rate, channels, frames)
    if code == 1 and bits == 16:
        out[44:] = pcm_chunk
        return bytes(out)

    step = bits // 8
    out_offset = 44
    if code == 3:
        for i in range(0, len(pcm_chunk), 4):
            val = struct.unpack_from("<f", pcm_chunk, i)[0]
            if math.isnan(val) or math.isinf(val):
                raise FeedbackAudioError(ERR_FEEDBACK_FORMAT)
            clamped = max(-1.0, min(1.0, float(val)))
            struct.pack_into("<h", out, out_offset, int(clamped * 32767.0))
            out_offset += 2
    elif bits == 8:
        for b in pcm_chunk:
            sample_u16 = ((b ^ 0x80) << 8) & 0xFFFF
            struct.pack_into("<H", out, out_offset, sample_u16)
            out_offset += 2
    else:
        # 24-bit or 32-bit signed little-endian PCM: upper 16 bits hold the 16-bit sample
        msb_shift = step - 2
        for i in range(0, len(pcm_chunk), step):
            out[out_offset] = pcm_chunk[i + msb_shift]
            out[out_offset + 1] = pcm_chunk[i + msb_shift + 1]
            out_offset += 2

    return bytes(out)


def feedback_sound_id(wave: bytes) -> str:
    return hashlib.sha256(wave).hexdigest()


_CHIME_CACHE: dict[bool, bytes] = {}
_CHIME_LOCK = threading.Lock()


def feedback_chime(enabled: bool) -> bytes:
    """Synthesize the 180 ms ascending/descending musical fifth chime WAV."""
    with _CHIME_LOCK:
        cached = _CHIME_CACHE.get(bool(enabled))
        if cached is not None:
            return cached

    rate = 44100
    frames = (rate * 18) // 100
    notes = (523.25, 783.99) if enabled else (783.99, 523.25)
    wave = new_feedback_wav(rate, 1, frames)
    two_pi = 2.0 * math.pi
    fade_denom = 0.015 * rate

    for i in range(frames):
        value = 0.0
        for j, freq in enumerate(notes):
            t = (i / rate) - (0.065 * j)
            if t < 0.0:
                continue
            phase = two_pi * freq * t
            attack = 0.5 - 0.5 * math.cos(math.pi * min(1.0, t / 0.005))
            value += attack * math.exp(-25.0 * t) * (0.86 * math.sin(phase) + 0.14 * math.sin(phase * 2.0))
        fade = min(1.0, (frames - 1 - i) / fade_denom)
        sample = int(value * fade * 6200.0)
        struct.pack_into("<h", wave, 44 + 2 * i, sample)

    result = bytes(wave)
    with _CHIME_LOCK:
        _CHIME_CACHE[bool(enabled)] = result
    return result


# ---------------------------------------------------------------------------
# Local file safety & custom WAV sound store
# ---------------------------------------------------------------------------

def _read_local_regular_file(path: Path, limit: int, *, reject_hardlinks: bool = False) -> bytes:
    try:
        path_str = os.fspath(path)
    except TypeError as exc:
        raise FeedbackAudioError(ERR_FEEDBACK_FILE) from exc
    if not path_str or "\x00" in str(path_str):
        raise FeedbackAudioError(ERR_FEEDBACK_FILE)

    p = Path(path_str)
    if not p.is_absolute() or p.is_symlink() or p.parent.is_symlink():
        raise FeedbackAudioError(ERR_FEEDBACK_FILE)

    flags = os.O_RDONLY | getattr(os, "O_CLOEXEC", 0) | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(p, flags)
    except OSError as exc:
        raise FeedbackAudioError(ERR_FEEDBACK_FILE) from exc

    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode):
            raise FeedbackAudioError(ERR_FEEDBACK_FILE)
        if reject_hardlinks and st.st_nlink > 1:
            raise FeedbackAudioError(ERR_FEEDBACK_FILE)
        if st.st_size < 0 or st.st_size > limit:
            raise FeedbackAudioError(ERR_FEEDBACK_FILE)
        chunks: list[bytes] = []
        remaining = st.st_size
        while remaining > 0:
            chunk = os.read(fd, min(65536, remaining))
            if not chunk:
                break
            chunks.append(chunk)
            remaining -= len(chunk)
        raw = b"".join(chunks)
        if len(raw) != st.st_size:
            raise FeedbackAudioError(ERR_FEEDBACK_FILE)
        return raw
    finally:
        os.close(fd)


def _write_atomic_bytes(path: Path, payload: bytes) -> None:
    try:
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        if path.parent.is_symlink():
            raise FeedbackAudioError(ERR_FEEDBACK_STORE)
        fd, tmp_name = tempfile.mkstemp(dir=path.parent, prefix=".tmp-padrelay-")
    except OSError as exc:
        raise FeedbackAudioError(ERR_FEEDBACK_STORE) from exc

    tmp_path = Path(tmp_name)
    try:
        try:
            os.fchmod(fd, 0o600)
        except (AttributeError, OSError):
            pass
        with os.fdopen(fd, "wb") as handle:
            handle.write(payload)
            handle.flush()
        os.replace(tmp_path, path)
    except OSError as exc:
        tmp_path.unlink(missing_ok=True)
        raise FeedbackAudioError(ERR_FEEDBACK_STORE) from exc


class _SoundStore:
    """Content-addressed custom WAV repository under ``config_dir / 'sounds'``."""

    def __init__(self, config_dir: Path) -> None:
        self.config_dir = Path(config_dir).resolve(strict=False)
        self.sounds_dir = self.config_dir / "sounds"

    def import_wav(self, source_path: Path | str) -> str:
        raw_str = str(source_path)
        if not raw_str or "\x00" in raw_str:
            raise FeedbackAudioError(ERR_FEEDBACK_FILE)
        p = Path(raw_str)
        if not p.is_absolute() or os.path.normpath(raw_str) != raw_str.rstrip("/"):
            raise FeedbackAudioError(ERR_FEEDBACK_FILE)
        if p.suffix.lower() != ".wav":
            raise FeedbackAudioError(ERR_FEEDBACK_FILE)

        raw = _read_local_regular_file(p, MAX_FEEDBACK_BYTES, reject_hardlinks=True)
        wave = clean_feedback_wav(raw)
        sound_id = feedback_sound_id(wave)
        _write_atomic_bytes(self.sounds_dir / f"{sound_id}.wav", wave)
        safe_label = "".join(ch for ch in p.name if ord(ch) >= 0x20 and ord(ch) != 0x7F)[:200]
        if safe_label:
            try:
                _write_atomic_bytes(self.sounds_dir / f"{sound_id}.txt", safe_label.encode("utf-8"))
            except FeedbackAudioError:
                pass
        return sound_id

    def sound_name(self, sound_id: str) -> str:
        if sound_id in ("", BUILTIN_SOUND):
            return "Built-in chime"
        if valid_feedback_sound(sound_id):
            txt_path = self.sounds_dir / f"{sound_id}.txt"
            try:
                raw = _read_local_regular_file(txt_path, 1024)
                name = raw.decode("utf-8", errors="strict").strip()
                if (
                    name
                    and Path(name).name == name
                    and name.lower().endswith(".wav")
                    and all(ord(ch) >= 0x20 and ord(ch) != 0x7F for ch in name)
                ):
                    return name
            except (FeedbackAudioError, UnicodeDecodeError, OSError):
                pass
        return "Custom sound"

    def list_stored_ids(self, limit: int = 32) -> list[str]:
        if not self.sounds_dir.is_dir() or self.sounds_dir.is_symlink():
            return []
        found: list[str] = []
        try:
            entries = sorted(self.sounds_dir.iterdir(), key=lambda item: item.name)
        except OSError:
            return []
        for item in entries:
            if item.suffix.lower() != ".wav":
                continue
            stem = item.stem
            if valid_feedback_sound(stem) and stem not in found:
                found.append(stem)
                if len(found) >= limit:
                    break
        return found

    def load_playback_wav(self, sound_id: str) -> bytes:
        """Load, integrity-verify, and apply -6 dB playback headroom once."""
        if not sound_id or not valid_feedback_sound(sound_id):
            raise FeedbackAudioError(ERR_FEEDBACK_MISSING)
        wav_path = self.sounds_dir / f"{sound_id}.wav"
        try:
            raw = _read_local_regular_file(wav_path, MAX_FEEDBACK_BYTES)
        except FeedbackAudioError as exc:
            raise FeedbackAudioError(ERR_FEEDBACK_MISSING) from exc
        if feedback_sound_id(raw) != sound_id:
            raise FeedbackAudioError(ERR_FEEDBACK_MISSING)
        try:
            clean = clean_feedback_wav(raw)
        except FeedbackAudioError as exc:
            raise FeedbackAudioError(ERR_FEEDBACK_MISSING) from exc

        buf = bytearray(clean)
        for offset in range(44, len(buf), 2):
            sample = struct.unpack_from("<h", buf, offset)[0]
            # Truncate toward zero (matches Go's `sample / 2` -6 dB headroom)
            attenuated = int(sample / 2)
            struct.pack_into("<h", buf, offset, attenuated)
        return bytes(buf)


# ---------------------------------------------------------------------------
# Non-blocking coalescing audio worker & Linux playback backend
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class _AudioCue:
    sound_id: str
    enabled: bool
    preloaded_wav: bytes | None = None


class _CoalescingAudioPlayer:
    """Single background worker replacing stale queued or active cues."""

    def __init__(
        self,
        store: _SoundStore,
        play_fn: Callable[[bytes, threading.Event], None] | None = None,
    ) -> None:
        self._store = store
        self._custom_play_fn = play_fn
        self._lock = threading.Lock()
        self._wake = threading.Event()
        self._cancel_current = threading.Event()
        self._pending: _AudioCue | None = None
        self._active_proc: subprocess.Popen[bytes] | None = None
        self._worker: threading.Thread | None = None
        self._closed = False

    def queue(self, cue: _AudioCue) -> None:
        with self._lock:
            if self._closed:
                return
            self._pending = cue
            self._cancel_current.set()
            self._terminate_active_proc_locked()
            if self._worker is None:
                self._worker = threading.Thread(
                    target=self._run,
                    name="padrelay-feedback-audio",
                    daemon=True,
                )
                self._worker.start()
            self._wake.set()

    def close(self) -> None:
        worker: threading.Thread | None = None
        with self._lock:
            if self._closed:
                return
            self._closed = True
            self._pending = None
            self._cancel_current.set()
            self._terminate_active_proc_locked()
            worker = self._worker
            self._wake.set()
        if worker is not None and worker.is_alive() and threading.current_thread() is not worker:
            worker.join(timeout=1.5)

    def _terminate_active_proc_locked(self) -> None:
        proc = self._active_proc
        if proc is not None and proc.poll() is None:
            try:
                proc.terminate()
            except OSError:
                pass

    def _run(self) -> None:
        while True:
            self._wake.wait()
            with self._lock:
                self._wake.clear()
                if self._closed:
                    return
                cue = self._pending
                self._pending = None
                if cue is None:
                    continue
                cancel_ev = threading.Event()
                self._cancel_current = cancel_ev

            wave = cue.preloaded_wav
            if wave is None and cue.sound_id:
                try:
                    wave = self._store.load_playback_wav(cue.sound_id)
                except FeedbackAudioError:
                    wave = None
            if wave is None:
                wave = feedback_chime(cue.enabled)

            with self._lock:
                if self._closed or self._pending is not None or cancel_ev.is_set():
                    continue

            if self._custom_play_fn is not None:
                try:
                    self._custom_play_fn(wave, cancel_ev)
                except Exception:
                    pass
            else:
                self._play_linux_wav(wave, cancel_ev)

    def _play_linux_wav(self, wave: bytes, cancel_ev: threading.Event) -> None:
        if len(wave) < 44 or cancel_ev.is_set():
            return
        channels, rate = struct.unpack_from("<HI", wave, 22)
        pcm = wave[44:]

        # 1. PipeWire pw-play using an in-memory seekable memfd when available
        pw_play = shutil.which("pw-play")
        if pw_play and hasattr(os, "memfd_create"):
            memfd = -1
            try:
                memfd = os.memfd_create("padrelay-cue", getattr(os, "MFD_CLOEXEC", 0))
                os.write(memfd, wave)
                os.lseek(memfd, 0, os.SEEK_SET)
                if self._spawn_and_wait(
                    [pw_play, "--media-role=Notification", f"/proc/self/fd/{memfd}"],
                    stdin_bytes=None,
                    cancel_ev=cancel_ev,
                    pass_fds=(memfd,),
                ):
                    return
            except OSError:
                pass
            finally:
                if memfd >= 0:
                    try:
                        os.close(memfd)
                    except OSError:
                        pass

        # 2. PulseAudio / PipeWire-Pulse paplay raw PCM on stdin
        paplay = shutil.which("paplay")
        if paplay and not cancel_ev.is_set():
            if self._spawn_and_wait(
                [
                    paplay,
                    "--raw",
                    "--format=s16le",
                    f"--rate={rate}",
                    f"--channels={channels}",
                ],
                stdin_bytes=pcm,
                cancel_ev=cancel_ev,
            ):
                return

        # 3. ALSA aplay raw PCM on stdin
        aplay = shutil.which("aplay")
        if aplay and not cancel_ev.is_set():
            self._spawn_and_wait(
                [
                    aplay,
                    "-q",
                    "-t",
                    "raw",
                    "-f",
                    "S16_LE",
                    "-r",
                    str(rate),
                    "-c",
                    str(channels),
                    "-",
                ],
                stdin_bytes=pcm,
                cancel_ev=cancel_ev,
            )

    def _spawn_and_wait(
        self,
        cmd: Sequence[str],
        *,
        stdin_bytes: bytes | None,
        cancel_ev: threading.Event,
        pass_fds: Sequence[int] = (),
    ) -> bool:
        if cancel_ev.is_set():
            return False
        proc: subprocess.Popen[bytes] | None = None
        try:
            proc = subprocess.Popen(
                list(cmd),
                stdin=subprocess.PIPE if stdin_bytes is not None else subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                pass_fds=tuple(pass_fds),
            )
            with self._lock:
                if self._closed or cancel_ev.is_set():
                    proc.terminate()
                    proc.wait(timeout=0.5)
                    return True
                self._active_proc = proc

            if stdin_bytes is not None and proc.stdin is not None:
                try:
                    proc.stdin.write(stdin_bytes)
                except (BrokenPipeError, OSError):
                    pass
                finally:
                    try:
                        proc.stdin.close()
                    except OSError:
                        pass

            proc.wait(timeout=4.5)
            return proc.returncode == 0 or cancel_ev.is_set()
        except subprocess.TimeoutExpired:
            if proc is not None:
                proc.kill()
                proc.wait()
            return False
        except OSError:
            return False
        finally:
            with self._lock:
                if self._active_proc is proc:
                    self._active_proc = None


# ---------------------------------------------------------------------------
# HD Branded Non-Focus GTK3/Cairo Overlay + Wayland Notification Fallback
# ---------------------------------------------------------------------------

def is_wayland_display(display: Gdk.Display | None = None) -> bool:
    """Return True when GTK3 is running on a native Wayland GDK display."""
    disp = display or Gdk.Display.get_default()
    if disp is None:
        return bool(os.environ.get("WAYLAND_DISPLAY")) and os.environ.get("GDK_BACKEND", "").lower() != "x11"
    type_name = type(disp).__name__.lower()
    if "wayland" in type_name:
        return True
    if "x11" in type_name:
        return False
    return "wayland" in (disp.get_name() or "").lower()


def compute_overlay_bounds(
    work: Gdk.Rectangle,
    width: int,
    height: int,
    corner: int,
    *,
    margin: int = 20,
    y_offset: int = 0,
) -> tuple[int, int]:
    """Compute ``(x, y)`` workarea placement matching Windows ``noticeBounds``."""
    top = work.y + y_offset
    usable_height = max(height, work.height - y_offset)
    bottom = top + usable_height

    x = (work.x + margin) if (corner & 1) else (work.x + work.width - width - margin)
    y = (bottom - height - margin) if (corner & 2) else (top + margin)

    x = max(work.x, min(x, work.x + max(0, work.width - width)))
    y = max(top, min(y, bottom - height))
    return int(x), int(y)


def _rounded_rect_path(cr: cairo.Context, x: float, y: float, w: float, h: float, r: float) -> None:
    r = max(0.0, min(r, w / 2.0, h / 2.0))
    cr.new_sub_path()
    cr.arc(x + w - r, y + r, r, -math.pi / 2.0, 0.0)
    cr.arc(x + w - r, y + h - r, r, 0.0, math.pi / 2.0)
    cr.arc(x + r, y + h - r, r, math.pi / 2.0, math.pi)
    cr.arc(x + r, y + r, r, math.pi, 3.0 * math.pi / 2.0)
    cr.close_path()


def _draw_fallback_logo(cr: cairo.Context, x: float, y: float, size: float) -> None:
    """Vector PadRelay emblem fallback when ``icon_path`` is unavailable."""
    cr.save()
    _rounded_rect_path(cr, x, y, size, size, size * 0.26)
    cr.set_source_rgb(0xFF / 255.0, 0x70 / 255.0, 0x5F / 255.0)
    cr.fill()

    cx = x + size * 0.5
    cy = y + size * 0.52
    cr.set_source_rgb(0x16 / 255.0, 0x17 / 255.0, 0x1C / 255.0)
    _rounded_rect_path(cr, cx - size * 0.28, cy - size * 0.16, size * 0.56, size * 0.30, size * 0.12)
    cr.fill()

    cr.set_source_rgb(0xF6 / 255.0, 0xF7 / 255.0, 0xFB / 255.0)
    cr.arc(cx - size * 0.12, cy - size * 0.01, size * 0.055, 0.0, 2.0 * math.pi)
    cr.fill()
    cr.arc(cx + size * 0.12, cy - size * 0.01, size * 0.055, 0.0, 2.0 * math.pi)
    cr.fill()
    cr.restore()


class _OverlayBanner:
    """HiDPI Cairo-rendered non-focus click-through PadRelay popup card."""

    CARD_HEIGHT = 66
    MIN_WIDTH = 218
    MAX_WIDTH = 336
    LEFT_TEXT_X = 65
    ICON_SIZE = 38
    CORNER_RADIUS = 14

    def __init__(self, icon_path: Path, *, is_battery: bool = False) -> None:
        self.icon_path = Path(icon_path)
        self.is_battery = is_battery
        self.current_notice: NoticeInfo | None = None
        self.width = self.MIN_WIDTH
        self.height = self.CARD_HEIGHT
        self._hide_timer_id = 0
        self._pixbuf_cache: dict[int, GdkPixbuf.Pixbuf | None] = {}
        self._window: Gtk.Window | None = None
        self._area: Gtk.DrawingArea | None = None

    @property
    def visible(self) -> bool:
        return bool(self._window is not None and self._window.get_visible())

    @property
    def window(self) -> Gtk.Window | None:
        return self._window

    def _ensure_window(self) -> Gtk.Window:
        if self._window is not None:
            return self._window

        win = Gtk.Window(type=Gtk.WindowType.POPUP)
        win.set_title("PadRelay Notice")
        win.set_role("padrelay-overlay")
        win.set_decorated(False)
        win.set_resizable(False)
        win.set_skip_taskbar_hint(True)
        win.set_skip_pager_hint(True)
        win.set_accept_focus(False)
        win.set_focus_on_map(False)
        win.set_can_focus(False)
        win.set_keep_above(True)
        win.set_type_hint(Gdk.WindowTypeHint.NOTIFICATION)
        win.set_app_paintable(True)

        screen = win.get_screen()
        if screen is not None:
            rgba = screen.get_rgba_visual()
            if rgba is not None:
                win.set_visual(rgba)

        area = Gtk.DrawingArea()
        area.set_can_focus(False)
        area.connect("draw", self._on_draw)
        win.add(area)
        win.connect("realize", self._on_realize)
        win.connect("size-allocate", lambda *_: self._apply_click_through())

        self._window = win
        self._area = area
        return win

    def _on_realize(self, win: Gtk.Window) -> None:
        gdk_win = win.get_window()
        if gdk_win is not None:
            try:
                gdk_win.set_override_redirect(True)
            except Exception:
                pass
            try:
                gdk_win.set_accept_focus(False)
                gdk_win.set_focus_on_map(False)
            except Exception:
                pass
        self._apply_click_through()

    def _apply_click_through(self) -> None:
        if self._window is None:
            return
        empty_region = cairo.Region()
        try:
            self._window.input_shape_combine_region(empty_region)
        except Exception:
            pass
        gdk_win = self._window.get_window()
        if gdk_win is not None:
            try:
                gdk_win.input_shape_combine_region(empty_region, 0, 0)
            except Exception:
                pass

    def _measure_card_width(self, text: str) -> int:
        probe = cairo.ImageSurface(cairo.FORMAT_ARGB32, 8, 8)
        cr = cairo.Context(probe)
        layout = PangoCairo.create_layout(cr)
        layout.set_font_description(Pango.FontDescription("Inter, Ubuntu, Cantarell, Sans Semi-Bold 14"))
        layout.set_text(text, -1)
        px_w, _ = layout.get_pixel_size()
        return max(self.MIN_WIDTH, min(self.MAX_WIDTH, self.LEFT_TEXT_X + px_w + 20))

    def _load_logo_pixbuf(self, device_scale: int) -> GdkPixbuf.Pixbuf | None:
        scale = max(1, int(device_scale))
        if scale in self._pixbuf_cache:
            return self._pixbuf_cache[scale]
        pixbuf: GdkPixbuf.Pixbuf | None = None
        if self.icon_path.is_file():
            target_px = self.ICON_SIZE * scale
            try:
                pixbuf = GdkPixbuf.Pixbuf.new_from_file_at_scale(
                    str(self.icon_path), target_px, target_px, True
                )
            except Exception:
                pixbuf = None
        self._pixbuf_cache[scale] = pixbuf
        return pixbuf

    def render_to_surface(self, notice: NoticeInfo, scale: int = 1) -> cairo.ImageSurface:
        """Render the branded card directly to an offscreen HiDPI Cairo surface."""
        scale = max(1, int(scale))
        width = self._measure_card_width(notice.text)
        height = self.CARD_HEIGHT
        surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, width * scale, height * scale)
        surface.set_device_scale(float(scale), float(scale))
        cr = cairo.Context(surface)
        self.paint_card(cr, notice, width, height, device_scale=scale)
        surface.flush()
        return surface

    def paint_card(
        self,
        cr: cairo.Context,
        notice: NoticeInfo,
        width: int,
        height: int,
        *,
        device_scale: int = 1,
    ) -> None:
        cr.save()
        cr.set_operator(cairo.OPERATOR_SOURCE)
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.0)
        cr.paint()
        cr.set_operator(cairo.OPERATOR_OVER)

        # Crisp rounded card body + 1px inner-aligned border
        _rounded_rect_path(cr, 0.5, 0.5, width - 1.0, height - 1.0, self.CORNER_RADIUS)
        cr.set_source_rgba(*OVERLAY_FRAME_RGB, 1.0)
        cr.fill_preserve()
        cr.set_line_width(1.2)
        cr.set_source_rgba(*OVERLAY_BORDER_RGB, 1.0)
        cr.stroke()

        # Branded PadRelay icon at native HiDPI pixel density
        icon_pad = (height - self.ICON_SIZE) / 2.0
        pixbuf = self._load_logo_pixbuf(device_scale)
        if pixbuf is not None:
            cr.save()
            cr.translate(icon_pad, icon_pad)
            cr.scale(1.0 / device_scale, 1.0 / device_scale)
            Gdk.cairo_set_source_pixbuf(cr, pixbuf, 0.0, 0.0)
            cr.get_source().set_filter(cairo.FILTER_BILINEAR)
            cr.paint()
            cr.restore()
        else:
            _draw_fallback_logo(cr, icon_pad, icon_pad, float(self.ICON_SIZE))

        # State label & semantic accent color (matches notice_paint_windows.go)
        if notice.state == "active":
            state_label = "Active"
            accent_rgb = OVERLAY_LIVE_RGB
        elif notice.state == "battery":
            state_label = "Low battery"
            accent_rgb = OVERLAY_RESTORED_RGB
        else:
            state_label = "Restored"
            accent_rgb = OVERLAY_RESTORED_RGB

        # Subtle vertical state indicator pill between logo and text
        _rounded_rect_path(cr, 56.5, 15.0, 2.5, height - 30.0, 1.25)
        cr.set_source_rgba(*accent_rgb, 0.92)
        cr.fill()

        # Top caption: "PadRelay  ·  <State>"
        caption_font = Pango.FontDescription("Inter, Ubuntu, Cantarell, Sans Semi-Bold 9.5")
        brand_layout = PangoCairo.create_layout(cr)
        brand_layout.set_font_description(caption_font)
        brand_layout.set_text("PadRelay", -1)
        brand_w, _ = brand_layout.get_pixel_size()

        cr.move_to(self.LEFT_TEXT_X, 11.0)
        cr.set_source_rgba(*OVERLAY_SECONDARY_RGB, 1.0)
        PangoCairo.show_layout(cr, brand_layout)

        state_layout = PangoCairo.create_layout(cr)
        state_layout.set_font_description(caption_font)
        state_layout.set_text(f"·  {state_label}", -1)
        cr.move_to(self.LEFT_TEXT_X + brand_w + 7.0, 11.0)
        cr.set_source_rgba(*accent_rgb, 1.0)
        PangoCairo.show_layout(cr, state_layout)

        # Primary title: set name / Base controls / battery status
        title_layout = PangoCairo.create_layout(cr)
        title_layout.set_font_description(
            Pango.FontDescription("Inter, Ubuntu, Cantarell, Sans Semi-Bold 14")
        )
        avail_w = max(40, width - self.LEFT_TEXT_X - 14)
        title_layout.set_width(avail_w * Pango.SCALE)
        title_layout.set_ellipsize(Pango.EllipsizeMode.END)
        title_layout.set_single_paragraph_mode(True)
        title_layout.set_text(notice.text, -1)

        cr.move_to(self.LEFT_TEXT_X, 29.0)
        cr.set_source_rgba(*OVERLAY_TEXT_RGB, 1.0)
        PangoCairo.show_layout(cr, title_layout)
        cr.restore()

    def _on_draw(self, widget: Gtk.Widget, cr: cairo.Context) -> bool:
        if self.current_notice is None:
            return False
        scale = max(1, int(widget.get_scale_factor()))
        alloc = widget.get_allocation()
        w = alloc.width if alloc.width > 1 else self.width
        h = alloc.height if alloc.height > 1 else self.height
        self.paint_card(cr, self.current_notice, w, h, device_scale=scale)
        return True

    def _monitor_workarea(self, parent: Gtk.Window | None) -> Gdk.Rectangle:
        display = Gdk.Display.get_default()
        if display is not None:
            monitor = None
            if parent is not None and parent.get_window() is not None:
                monitor = display.get_monitor_at_window(parent.get_window())
            if monitor is None:
                monitor = display.get_primary_monitor() or (
                    display.get_monitor(0) if display.get_n_monitors() > 0 else None
                )
            if monitor is not None:
                work = monitor.get_workarea()
                if work.width > 0 and work.height > 0:
                    return work
        fallback = Gdk.Rectangle()
        fallback.x, fallback.y, fallback.width, fallback.height = 0, 0, 1920, 1080
        return fallback

    def show(
        self,
        notice: NoticeInfo,
        *,
        parent: Gtk.Window | None = None,
        duration_ms: int = SET_NOTICE_DURATION_MS,
    ) -> None:
        self._cancel_timer()
        if notice.corner == NOTICE_OFF:
            self.hide()
            return

        self.current_notice = notice
        self.width = self._measure_card_width(notice.text)
        self.height = self.CARD_HEIGHT

        win = self._ensure_window()
        assert self._area is not None
        self._area.set_size_request(self.width, self.height)
        win.resize(self.width, self.height)

        work = self._monitor_workarea(parent)
        y_offset = (self.height + 10) if self.is_battery else 0
        x, y = compute_overlay_bounds(
            work,
            self.width,
            self.height,
            notice.corner,
            y_offset=y_offset,
        )
        win.move(x, y)
        win.show_all()
        win.move(x, y)
        self._apply_click_through()
        self._area.queue_draw()

        self._hide_timer_id = GLib.timeout_add(max(50, int(duration_ms)), self._on_timeout)

    def _on_timeout(self) -> bool:
        self._hide_timer_id = 0
        self.hide()
        return False

    def _cancel_timer(self) -> None:
        if self._hide_timer_id:
            GLib.source_remove(self._hide_timer_id)
            self._hide_timer_id = 0

    def hide(self) -> None:
        self._cancel_timer()
        if self._window is not None:
            self._window.hide()

    def close(self) -> None:
        self._cancel_timer()
        if self._window is not None:
            self._window.destroy()
            self._window = None
            self._area = None
        self._pixbuf_cache.clear()


class _WaylandNotificationFallback:
    """Freedesktop D-Bus desktop notification fallback for native Wayland."""

    DBUS_NAME = "org.freedesktop.Notifications"
    DBUS_PATH = "/org/freedesktop/Notifications"
    DBUS_IFACE = "org.freedesktop.Notifications"

    def __init__(
        self,
        icon_path: Path,
        dbus_caller: Callable[..., int] | None = None,
    ) -> None:
        self.icon_path = Path(icon_path)
        self._dbus_caller = dbus_caller
        self._bus: Gio.DBusConnection | None = None
        self._bus_failed = False
        self._set_replaces_id = 0
        self._battery_replaces_id = 0

    def send(self, notice: NoticeInfo, *, duration_ms: int) -> bool:
        if notice.corner == NOTICE_OFF:
            return False

        if notice.state == "active":
            summary = "PadRelay  ·  Active"
            urgency = 1
        elif notice.state == "battery":
            summary = "PadRelay  ·  Low battery"
            urgency = 2
        else:
            summary = "PadRelay  ·  Restored"
            urgency = 1

        body = notice.text
        icon_str = str(self.icon_path) if self.icon_path.is_file() else "input-gaming"
        replaces_id = self._battery_replaces_id if notice.state == "battery" else self._set_replaces_id

        if self._dbus_caller is not None:
            new_id = int(
                self._dbus_caller(
                    app_name="PadRelay",
                    replaces_id=replaces_id,
                    app_icon=icon_str,
                    summary=summary,
                    body=body,
                    expire_timeout=int(duration_ms),
                    urgency=urgency,
                    state=notice.state,
                )
                or 0
            )
            self._store_replaces_id(notice.state, new_id)
            return True

        # 1. Standard org.freedesktop.Notifications over Gio.DBusConnection
        if not self._bus_failed:
            try:
                if self._bus is None:
                    self._bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
                hints = {
                    "transient": GLib.Variant("b", notice.state != "battery"),
                    "urgency": GLib.Variant("y", urgency),
                    "desktop-entry": GLib.Variant("s", "padrelay"),
                }
                params = GLib.Variant(
                    "(susssasa{sv}i)",
                    (
                        "PadRelay",
                        int(replaces_id),
                        icon_str,
                        summary,
                        body,
                        [],
                        hints,
                        int(duration_ms),
                    ),
                )
                reply = self._bus.call_sync(
                    self.DBUS_NAME,
                    self.DBUS_PATH,
                    self.DBUS_IFACE,
                    "Notify",
                    params,
                    GLib.VariantType.new("(u)"),
                    Gio.DBusCallFlags.NONE,
                    800,
                    None,
                )
                if reply is not None:
                    new_id = int(reply.unpack()[0])
                    self._store_replaces_id(notice.state, new_id)
                    return True
            except Exception:
                self._bus_failed = True

        # 2. Secondary fallback: registered Gio.Application notification
        app = Gio.Application.get_default()
        if app is not None and app.get_is_registered():
            try:
                gnotif = Gio.Notification.new(summary)
                gnotif.set_body(body)
                if self.icon_path.is_file():
                    gnotif.set_icon(Gio.FileIcon.new(Gio.File.new_for_path(str(self.icon_path))))
                notif_id = "padrelay-battery" if notice.state == "battery" else "padrelay-layer"
                app.send_notification(notif_id, gnotif)
                return True
            except Exception:
                pass

        # 3. Last-resort CLI notify-send if installed
        notify_send = shutil.which("notify-send")
        if notify_send:
            try:
                subprocess.Popen(
                    [
                        notify_send,
                        "-a",
                        "PadRelay",
                        "-i",
                        icon_str,
                        "-t",
                        str(int(duration_ms)),
                        summary,
                        body,
                    ],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
                return True
            except OSError:
                pass
        return False

    def _store_replaces_id(self, state: str, new_id: int) -> None:
        if new_id > 0:
            if state == "battery":
                self._battery_replaces_id = new_id
            else:
                self._set_replaces_id = new_id

    def reset(self) -> None:
        self._set_replaces_id = 0
        self._battery_replaces_id = 0


class _NoticePresenter:
    """Routes visual alerts to X11 HD branded overlays or Wayland notifications."""

    def __init__(
        self,
        icon_path: Path,
        *,
        wayland_detector: Callable[[], bool] | None = None,
        wayland_notifier: _WaylandNotificationFallback | None = None,
    ) -> None:
        self.icon_path = Path(icon_path)
        self._wayland_detector = wayland_detector or is_wayland_display
        self.set_banner = _OverlayBanner(self.icon_path, is_battery=False)
        self.battery_banner = _OverlayBanner(self.icon_path, is_battery=True)
        self.wayland = wayland_notifier or _WaylandNotificationFallback(self.icon_path)
        self._closed = False

    def is_wayland(self) -> bool:
        return bool(self._wayland_detector())

    def show(
        self,
        notice: NoticeInfo,
        *,
        parent: Gtk.Window | None = None,
    ) -> None:
        if self._closed:
            return
        duration = BATTERY_NOTICE_DURATION_MS if notice.state == "battery" else SET_NOTICE_DURATION_MS
        if self.is_wayland():
            if notice.corner != NOTICE_OFF:
                self.wayland.send(notice, duration_ms=duration)
            return

        banner = self.battery_banner if notice.state == "battery" else self.set_banner
        try:
            banner.show(notice, parent=parent, duration_ms=duration)
        except Exception:
            if notice.corner != NOTICE_OFF:
                self.wayland.send(notice, duration_ms=duration)

    def hide_all(self) -> None:
        self.set_banner.hide()
        self.battery_banner.hide()
        self.wayland.reset()

    def close(self) -> None:
        self._closed = True
        self.set_banner.close()
        self.battery_banner.close()
        self.wayland.reset()


# ---------------------------------------------------------------------------
# Modal GTK3 Configuration Dialog (.configure)
# ---------------------------------------------------------------------------

class _FeedbackDialog:
    """Modal GTK3 editor for game vibration, global battery alerts, and set cues."""

    def __init__(
        self,
        owner: Feedback,
        game_id: str,
        layers: Sequence[str],
        *,
        wav_chooser: Callable[[Gtk.Window], Path | None] | None = None,
        error_reporter: Callable[[Gtk.Window, str], None] | None = None,
    ) -> None:
        self.owner = owner
        self.game_key = normalize_game_key(game_id)
        self._wav_chooser = wav_chooser
        self._error_reporter = error_reporter

        # Deduplicate non-base layers while preserving user order and display labels
        self.layer_keys: list[str] = []
        self.layer_labels: dict[str, str] = {}
        for raw_layer in layers or ():
            key = normalize_layer_key(raw_layer)
            if not key or key in self.layer_labels:
                continue
            self.layer_keys.append(key)
            self.layer_labels[key] = format_layer_label(raw_layer)

        self.initial_rumble_scale = owner._read_parent_rumble_scale()
        self.draft_rumble_scale = self.initial_rumble_scale
        self.draft_battery_alert = owner.battery_alert
        self.draft_sets: dict[str, LayerFeedbackConfig] = {
            key: owner.layer_config(self.game_key, key).clone() for key in self.layer_keys
        }

        # Select parent's currently edited layer if present
        active_parent_layer = normalize_layer_key(
            getattr(getattr(owner.parent, "draft", None), "layer", "")
        )
        self.current_layer_key = (
            active_parent_layer if active_parent_layer in self.draft_sets else (self.layer_keys[0] if self.layer_keys else "")
        )

        # Keep imported custom sound digests selectable across directions & sets
        self.sound_ids: list[str] = ["", BUILTIN_SOUND]
        for cfg in self.draft_sets.values():
            for sid in (cfg.on_sound, cfg.off_sound):
                if sid not in self.sound_ids and valid_feedback_sound(sid):
                    self.sound_ids.append(sid)
        for stored_id in owner._store.list_stored_ids():
            if stored_id not in self.sound_ids:
                self.sound_ids.append(stored_id)

        self.preview_presenter = _NoticePresenter(
            owner.icon_path,
            wayland_detector=owner._presenter.is_wayland,
            wayland_notifier=owner._presenter.wayland,
        )
        self._syncing = False
        self._has_custom_preset_row = False

        parent_win = owner.parent if isinstance(owner.parent, Gtk.Window) else None
        self.dialog = Gtk.Dialog(
            title="PadRelay  ·  Vibration & alerts",
            transient_for=parent_win,
            modal=True,
        )
        self.dialog.set_default_size(490, -1)
        self.dialog.set_resizable(False)
        self.dialog.get_style_context().add_class("padrelay-feedback-dialog")
        self._install_css()
        self._build_ui()

    def _install_css(self) -> None:
        screen = self.dialog.get_screen()
        if screen is None:
            return
        if getattr(screen, "_padrelay_feedback_css_installed", False):
            return
        provider = Gtk.CssProvider()
        provider.load_from_data(_SCOPED_FEEDBACK_CSS.encode("utf-8"))
        Gtk.StyleContext.add_provider_for_screen(
            screen, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )
        setattr(screen, "_padrelay_feedback_css_installed", True)

    def _profile_subtitle(self) -> str:
        parent = self.owner.parent
        library = getattr(parent, "library", None)
        if self.game_key and library is not None and hasattr(library, "profiles"):
            try:
                profs = library.profiles()
                if isinstance(profs, Mapping) and self.game_key in profs:
                    return str(profs[self.game_key])
            except Exception:
                pass
        if not self.game_key:
            return "Default profile"
        draft = getattr(parent, "draft", None)
        general = getattr(draft, "data", {}).get("general", {}) if draft is not None else {}
        raw_name = str(general.get("name") or "").strip()
        if raw_name and raw_name.lower() != "default":
            return raw_name
        return self.game_key

    def _build_ui(self) -> None:
        content = self.dialog.get_content_area()
        content.set_spacing(0)

        # Branded dialog header
        header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        header.get_style_context().add_class("padrelay-fb-header")
        if self.owner.icon_path.is_file():
            try:
                pix = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(self.owner.icon_path), 28, 28, True)
                header.pack_start(Gtk.Image.new_from_pixbuf(pix), False, False, 0)
            except Exception:
                pass
        title_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        title_lbl = Gtk.Label(label="Vibration & alerts", xalign=0.0)
        title_lbl.get_style_context().add_class("padrelay-fb-title")
        sub_lbl = Gtk.Label(label=self._profile_subtitle(), xalign=0.0)
        sub_lbl.get_style_context().add_class("padrelay-fb-subtitle")
        sub_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        sub_lbl.set_max_width_chars(38)
        title_box.pack_start(title_lbl, False, False, 0)
        title_box.pack_start(sub_lbl, False, False, 0)
        header.pack_start(title_box, True, True, 0)
        content.pack_start(header, False, False, 0)

        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        body.set_border_width(16)
        content.pack_start(body, True, True, 0)

        # 1. Game vibration + Global battery alert card
        global_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        global_card.get_style_context().add_class("padrelay-fb-section")
        body.pack_start(global_card, False, False, 0)

        rumble_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        rumble_title = Gtk.Label(label="Game vibration", xalign=0.0)
        rumble_title.get_style_context().add_class("padrelay-fb-heading")
        self.rumble_value_label = Gtk.Label(
            label=self._format_rumble_pct(self.draft_rumble_scale), xalign=1.0
        )
        self.rumble_value_label.get_style_context().add_class("padrelay-fb-subtitle")
        rumble_hdr.pack_start(rumble_title, True, True, 0)
        rumble_hdr.pack_start(self.rumble_value_label, False, False, 0)
        global_card.pack_start(rumble_hdr, False, False, 0)

        rumble_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.rumble_scale_widget = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, 0, 100, 1)
        self.rumble_scale_widget.set_draw_value(False)
        self.rumble_scale_widget.set_value(float(self.draft_rumble_scale))
        self.rumble_scale_widget.connect("value-changed", self._on_rumble_scale_changed)
        self.try_game_btn = Gtk.Button.new_with_label("Try vibration")
        self.try_game_btn.connect("clicked", lambda *_: self._on_try_game_vibration())
        rumble_row.pack_start(self.rumble_scale_widget, True, True, 0)
        rumble_row.pack_start(self.try_game_btn, False, False, 0)
        global_card.pack_start(rumble_row, False, False, 0)

        global_card.pack_start(Gtk.Separator(orientation=Gtk.Orientation.HORIZONTAL), False, False, 2)

        bat_lbl = Gtk.Label(label="Battery alert (all games)", xalign=0.0)
        bat_lbl.get_style_context().add_class("padrelay-fb-heading")
        global_card.pack_start(bat_lbl, False, False, 0)

        bat_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.battery_combo = Gtk.ComboBoxText()
        self.battery_combo.append("0", "Off")
        for pct in BATTERY_THRESHOLDS[1:]:
            self.battery_combo.append(str(pct), f"At {pct}% or lower")
        if not self.battery_combo.set_active_id(str(self.draft_battery_alert)):
            self.battery_combo.set_active_id("0")
        self.battery_combo.connect("changed", self._on_battery_changed)

        self.try_battery_btn = Gtk.Button.new_with_label("Preview alert")
        self.try_battery_btn.set_sensitive(self.draft_battery_alert > 0)
        self.try_battery_btn.connect("clicked", lambda *_: self._on_try_battery())
        bat_row.pack_start(self.battery_combo, True, True, 0)
        bat_row.pack_start(self.try_battery_btn, False, False, 0)
        global_card.pack_start(bat_row, False, False, 0)

        # 2. Per-set Action set changes card
        sets_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        sets_card.get_style_context().add_class("padrelay-fb-section")
        body.pack_start(sets_card, False, False, 0)

        sets_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        sets_title = Gtk.Label(label="Action set changes", xalign=0.0)
        sets_title.get_style_context().add_class("padrelay-fb-heading")
        sets_hdr.pack_start(sets_title, True, True, 0)

        self.set_combo: Gtk.ComboBoxText | None = None
        self.popup_combo: Gtk.ComboBoxText | None = None
        self.preset_combo: Gtk.ComboBoxText | None = None
        self.pulse_combo: Gtk.ComboBoxText | None = None
        self.length_combo: Gtk.ComboBoxText | None = None
        self.balance_combo: Gtk.ComboBoxText | None = None
        self.sound_on_combo: Gtk.ComboBoxText | None = None
        self.sound_off_combo: Gtk.ComboBoxText | None = None
        self.try_on_btn: Gtk.Button | None = None
        self.try_off_btn: Gtk.Button | None = None

        if not self.layer_keys:
            sets_card.pack_start(sets_hdr, False, False, 0)
            empty_help = Gtk.Label(
                label=(
                    "Choose + New set in the editor to switch controls with a shortcut. "
                    "Then come here to add a sound, a vibration or a pop-up."
                ),
                xalign=0.0,
            )
            empty_help.set_line_wrap(True)
            empty_help.set_max_width_chars(52)
            empty_help.get_style_context().add_class("padrelay-fb-dim")
            sets_card.pack_start(empty_help, False, False, 0)
        else:
            self.set_combo = self._make_combo(width_chars=18)
            for key in self.layer_keys:
                self.set_combo.append(key, self.layer_labels[key])
            self.set_combo.set_active_id(self.current_layer_key)
            self.set_combo.connect("changed", self._on_set_changed)
            sets_hdr.pack_start(self.set_combo, False, False, 0)
            sets_card.pack_start(sets_hdr, False, False, 0)

            # Row A: Screen pop-up & Haptic preset
            row_a = Gtk.Grid(column_spacing=10, row_spacing=4, column_homogeneous=True)
            row_a.attach(self._field_caption("Screen pop-up"), 0, 0, 1, 1)
            row_a.attach(self._field_caption("Haptic preset"), 1, 0, 1, 1)

            self.popup_combo = self._make_combo()
            for idx, name in enumerate(NOTICE_CORNERS):
                self.popup_combo.append(str(idx), name)
            self.popup_combo.connect("changed", self._on_popup_changed)

            self.preset_combo = self._make_combo()
            for idx, preset in enumerate(HAPTIC_PRESETS):
                self.preset_combo.append(str(idx), preset.name)
            self.preset_combo.connect("changed", self._on_preset_changed)

            row_a.attach(self.popup_combo, 0, 1, 1, 1)
            row_a.attach(self.preset_combo, 1, 1, 1, 1)
            sets_card.pack_start(row_a, False, False, 0)

            # Row B: Vibration strength, Length, Motor balance
            row_b = Gtk.Grid(column_spacing=8, row_spacing=4, column_homogeneous=False)
            row_b.attach(self._field_caption("Vibration"), 0, 0, 1, 1)
            row_b.attach(self._field_caption("Length"), 1, 0, 1, 1)
            row_b.attach(self._field_caption("Motor balance"), 2, 0, 1, 1)

            self.pulse_combo = self._make_combo(width_chars=9)
            self.pulse_combo.set_hexpand(True)
            for idx, title in enumerate(PULSE_STRENGTH_LABELS):
                self.pulse_combo.append(str(idx), title)
            self.pulse_combo.connect("changed", self._on_pulse_changed)

            self.length_combo = self._make_combo(width_chars=9)
            self.length_combo.set_hexpand(True)
            for ms, title in zip(PULSE_LENGTHS, PULSE_LENGTH_LABELS):
                self.length_combo.append(str(ms), title)
            self.length_combo.connect("changed", self._on_length_changed)

            self.balance_combo = self._make_combo(width_chars=15)
            self.balance_combo.set_hexpand(True)
            for idx, bal in enumerate(HAPTIC_BALANCES):
                self.balance_combo.append(str(idx), bal.name)
            self.balance_combo.connect("changed", self._on_balance_changed)

            row_b.attach(self.pulse_combo, 0, 1, 1, 1)
            row_b.attach(self.length_combo, 1, 1, 1, 1)
            row_b.attach(self.balance_combo, 2, 1, 1, 1)
            sets_card.pack_start(row_b, False, False, 0)

            # Row C: Sound when enabled & Sound on return to Base
            row_c = Gtk.Grid(column_spacing=10, row_spacing=4, column_homogeneous=True)
            row_c.attach(self._field_caption("Sound when enabled"), 0, 0, 1, 1)
            row_c.attach(self._field_caption("Sound on return to Base"), 1, 0, 1, 1)

            self.sound_on_combo = self._make_combo(width_chars=18)
            self.sound_off_combo = self._make_combo(width_chars=18)
            self._fill_sound_combos()
            self.sound_on_combo.connect("changed", lambda w: self._on_sound_changed(w, is_on=True))
            self.sound_off_combo.connect("changed", lambda w: self._on_sound_changed(w, is_on=False))

            row_c.attach(self.sound_on_combo, 0, 1, 1, 1)
            row_c.attach(self.sound_off_combo, 1, 1, 1, 1)
            sets_card.pack_start(row_c, False, False, 0)

            audio_help_text = (
                "Sounds play through Linux audio. Choose a local WAV up to 3 seconds long "
                "or use the built-in chime."
            )
            if self.preview_presenter.is_wayland():
                audio_help_text += " Wayland sessions deliver pop-ups as desktop notifications."
            audio_help = Gtk.Label(label=audio_help_text, xalign=0.0)
            audio_help.set_line_wrap(True)
            audio_help.set_max_width_chars(54)
            audio_help.get_style_context().add_class("padrelay-fb-dim")
            sets_card.pack_start(audio_help, False, False, 0)

            try_row = Gtk.Grid(column_spacing=10, column_homogeneous=True)
            self.try_on_btn = Gtk.Button.new_with_label("Try switching on")
            self.try_off_btn = Gtk.Button.new_with_label("Try switching off")
            self.try_on_btn.connect("clicked", lambda *_: self._on_try_switch(True))
            self.try_off_btn.connect("clicked", lambda *_: self._on_try_switch(False))
            try_row.attach(self.try_on_btn, 0, 0, 1, 1)
            try_row.attach(self.try_off_btn, 1, 0, 1, 1)
            sets_card.pack_start(try_row, False, False, 0)

        # Footer with live status label + Cancel / Use settings buttons
        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        footer.get_style_context().add_class("padrelay-fb-footer")
        self.status_label = Gtk.Label(
            label="Save in the editor to apply game vibration changes.", xalign=0.0
        )
        self.status_label.set_line_wrap(True)
        self.status_label.set_max_width_chars(34)
        self.status_label.get_style_context().add_class("padrelay-fb-status")

        self.cancel_btn = Gtk.Button.new_with_label("Cancel")
        self.cancel_btn.connect("clicked", lambda *_: self.dialog.response(Gtk.ResponseType.CANCEL))
        self.save_btn = Gtk.Button.new_with_label("Use settings")
        self.save_btn.get_style_context().add_class("suggested-action")
        self.save_btn.connect("clicked", lambda *_: self.dialog.response(Gtk.ResponseType.OK))

        footer.pack_start(self.status_label, True, True, 0)
        footer.pack_start(self.cancel_btn, False, False, 0)
        footer.pack_start(self.save_btn, False, False, 0)
        content.pack_start(footer, False, False, 0)

        if self.layer_keys:
            self._load_current_set_into_controls()
        content.show_all()

    @staticmethod
    def _field_caption(text: str) -> Gtk.Label:
        lbl = Gtk.Label(label=text, xalign=0.0)
        lbl.get_style_context().add_class("padrelay-fb-dim")
        return lbl

    @staticmethod
    def _make_combo(width_chars: int = 16) -> Gtk.ComboBoxText:
        combo = Gtk.ComboBoxText()
        cells = combo.get_cells()
        if cells:
            cells[0].set_property("ellipsize", Pango.EllipsizeMode.END)
            cells[0].set_property("width-chars", width_chars)
        return combo

    @staticmethod
    def _format_rumble_pct(pct: int) -> str:
        if pct <= 0:
            return "Off (0%)"
        if pct >= 100:
            return "Full (100%)"
        return f"{pct}%"

    def _fill_sound_combos(self) -> None:
        custom_names: list[tuple[str, str]] = []
        for sid in self.sound_ids[2:]:
            display = self.owner._store.sound_name(sid)
            if display == "Custom sound":
                display = f"Custom sound {len(custom_names) + 1}"
            custom_names.append((sid, display))

        for combo in (self.sound_on_combo, self.sound_off_combo):
            if combo is None:
                continue
            combo.remove_all()
            combo.append("off", "Off")
            combo.append(BUILTIN_SOUND, "Built-in chime")
            for sid, display in custom_names:
                combo.append(f"id:{sid}", display)
            combo.append("choose", "Choose WAV file…")

    @staticmethod
    def _sound_to_combo_id(sound_val: str) -> str:
        if not sound_val:
            return "off"
        if sound_val == BUILTIN_SOUND:
            return BUILTIN_SOUND
        return f"id:{sound_val}"

    def _sync_preset_combo(self, cfg: LayerFeedbackConfig) -> None:
        if self.preset_combo is None:
            return
        preset_idx = match_haptic_preset(cfg.vibration, cfg.pulse_ms)
        if preset_idx < 0:
            if not self._has_custom_preset_row:
                self.preset_combo.append("custom", "Custom")
                self._has_custom_preset_row = True
            self.preset_combo.set_active_id("custom")
        else:
            if self._has_custom_preset_row:
                self.preset_combo.remove(len(HAPTIC_PRESETS))
                self._has_custom_preset_row = False
            self.preset_combo.set_active_id(str(preset_idx))

    def _load_current_set_into_controls(self) -> None:
        if not self.current_layer_key or self.current_layer_key not in self.draft_sets:
            return
        cfg = self.draft_sets[self.current_layer_key]
        strength, balance, ok = decode_vibration(cfg.vibration)
        if not ok:
            strength, balance = 0, 0

        self._syncing = True
        try:
            if self.set_combo is not None:
                self.set_combo.set_active_id(self.current_layer_key)
            if self.popup_combo is not None:
                self.popup_combo.set_active_id(str(cfg.notice))
            if self.pulse_combo is not None:
                self.pulse_combo.set_active_id(str(strength))
            if self.length_combo is not None:
                length_val = cfg.pulse_ms if cfg.pulse_ms in PULSE_LENGTHS else 0
                self.length_combo.set_active_id(str(length_val))
                self.length_combo.set_sensitive(strength > 0)
            if self.balance_combo is not None:
                self.balance_combo.set_active_id(str(balance if strength > 0 else 0))
                self.balance_combo.set_sensitive(strength > 0)
            self._sync_preset_combo(cfg)
            if self.sound_on_combo is not None:
                if not self.sound_on_combo.set_active_id(self._sound_to_combo_id(cfg.on_sound)):
                    self.sound_on_combo.set_active_id("off")
            if self.sound_off_combo is not None:
                if not self.sound_off_combo.set_active_id(self._sound_to_combo_id(cfg.off_sound)):
                    self.sound_off_combo.set_active_id("off")
        finally:
            self._syncing = False

    def _on_rumble_scale_changed(self, widget: Gtk.Scale) -> None:
        pct = max(0, min(100, int(round(widget.get_value()))))
        self.draft_rumble_scale = pct
        self.rumble_value_label.set_text(self._format_rumble_pct(pct))

    def _on_battery_changed(self, widget: Gtk.ComboBoxText) -> None:
        raw = widget.get_active_id()
        try:
            val = int(raw) if raw is not None else 0
        except ValueError:
            val = 0
        if val not in BATTERY_THRESHOLDS:
            val = 0
        self.draft_battery_alert = val
        self.try_battery_btn.set_sensitive(val > 0)

    def _on_set_changed(self, widget: Gtk.ComboBoxText) -> None:
        if self._syncing:
            return
        active = widget.get_active_id()
        if active and active in self.draft_sets:
            self.current_layer_key = active
            self._load_current_set_into_controls()

    def _on_popup_changed(self, widget: Gtk.ComboBoxText) -> None:
        if self._syncing or not self.current_layer_key:
            return
        raw = widget.get_active_id()
        if raw is not None and raw.isdigit():
            val = int(raw)
            if 0 <= val <= 4:
                self.draft_sets[self.current_layer_key].notice = val

    def _on_preset_changed(self, widget: Gtk.ComboBoxText) -> None:
        if self._syncing or not self.current_layer_key:
            return
        raw = widget.get_active_id()
        if raw is None or raw == "custom" or not raw.isdigit():
            return
        idx = int(raw)
        if 0 <= idx < len(HAPTIC_PRESETS):
            preset = HAPTIC_PRESETS[idx]
            cfg = self.draft_sets[self.current_layer_key]
            cfg.vibration = encode_vibration(preset.strength, preset.balance)
            cfg.pulse_ms = preset.pulse_ms
            self._load_current_set_into_controls()

    def _on_pulse_changed(self, widget: Gtk.ComboBoxText) -> None:
        if self._syncing or not self.current_layer_key:
            return
        raw = widget.get_active_id()
        if raw is None or not raw.isdigit():
            return
        strength = int(raw)
        cfg = self.draft_sets[self.current_layer_key]
        _, prev_balance, ok = decode_vibration(cfg.vibration)
        if not ok:
            prev_balance = 0
        cfg.vibration = encode_vibration(strength, prev_balance)
        self._syncing = True
        try:
            if strength == 0 and self.balance_combo is not None:
                self.balance_combo.set_active_id("0")
            if self.length_combo is not None:
                self.length_combo.set_sensitive(strength > 0)
            if self.balance_combo is not None:
                self.balance_combo.set_sensitive(strength > 0)
            self._sync_preset_combo(cfg)
        finally:
            self._syncing = False

    def _on_length_changed(self, widget: Gtk.ComboBoxText) -> None:
        if self._syncing or not self.current_layer_key:
            return
        raw = widget.get_active_id()
        if raw is None or not raw.isdigit():
            return
        ms = int(raw)
        if ms in PULSE_LENGTHS:
            cfg = self.draft_sets[self.current_layer_key]
            cfg.pulse_ms = ms
            self._syncing = True
            try:
                self._sync_preset_combo(cfg)
            finally:
                self._syncing = False

    def _on_balance_changed(self, widget: Gtk.ComboBoxText) -> None:
        if self._syncing or not self.current_layer_key:
            return
        raw = widget.get_active_id()
        if raw is None or not raw.isdigit():
            return
        balance = int(raw)
        cfg = self.draft_sets[self.current_layer_key]
        strength, _, ok = decode_vibration(cfg.vibration)
        if ok and strength > 0 and 0 <= balance < len(HAPTIC_BALANCES):
            cfg.vibration = encode_vibration(strength, balance)
            self._syncing = True
            try:
                self._sync_preset_combo(cfg)
            finally:
                self._syncing = False

    def _on_sound_changed(self, widget: Gtk.ComboBoxText, *, is_on: bool) -> None:
        if self._syncing or not self.current_layer_key:
            return
        active = widget.get_active_id()
        if active is None:
            return
        cfg = self.draft_sets[self.current_layer_key]
        attr = "on_sound" if is_on else "off_sound"
        if active == "off":
            setattr(cfg, attr, "")
            return
        if active == BUILTIN_SOUND:
            setattr(cfg, attr, BUILTIN_SOUND)
            return
        if active.startswith("id:"):
            sid = active[3:]
            if valid_feedback_sound(sid):
                setattr(cfg, attr, sid)
            return
        if active == "choose":
            chosen = self._choose_wav_file()
            if chosen is not None:
                try:
                    imported_id = self.owner.import_sound(chosen)
                except FeedbackAudioError as exc:
                    self._report_error(str(exc))
                else:
                    setattr(cfg, attr, imported_id)
                    if imported_id not in self.sound_ids:
                        self.sound_ids.append(imported_id)
                    self._syncing = True
                    try:
                        self._fill_sound_combos()
                    finally:
                        self._syncing = False
            self._load_current_set_into_controls()

    def _choose_wav_file(self) -> Path | None:
        if self._wav_chooser is not None:
            return self._wav_chooser(self.dialog)

        chooser = Gtk.FileChooserDialog(
            title="Choose a sound up to 3 seconds long",
            transient_for=self.dialog,
            action=Gtk.FileChooserAction.OPEN,
        )
        chooser.set_modal(True)
        chooser.set_local_only(True)
        chooser.add_button("Cancel", Gtk.ResponseType.CANCEL)
        open_btn = chooser.add_button("Open", Gtk.ResponseType.OK)
        open_btn.get_style_context().add_class("suggested-action")

        wav_filter = Gtk.FileFilter()
        wav_filter.set_name("WAV sounds (*.wav)")
        wav_filter.add_pattern("*.wav")
        wav_filter.add_pattern("*.WAV")
        chooser.add_filter(wav_filter)

        selected: Path | None = None
        try:
            if chooser.run() == Gtk.ResponseType.OK:
                filename = chooser.get_filename()
                if filename:
                    selected = Path(filename)
        finally:
            chooser.destroy()
        return selected

    def _report_error(self, message: str) -> None:
        self.status_label.set_text(message)
        if self._error_reporter is not None:
            self._error_reporter(self.dialog, message)
            return
        err_dlg = Gtk.MessageDialog(
            transient_for=self.dialog,
            modal=True,
            message_type=Gtk.MessageType.ERROR,
            buttons=Gtk.ButtonsType.NONE,
            text="Could not use sound file",
        )
        err_dlg.format_secondary_text(message)
        ok_btn = err_dlg.add_button("OK", Gtk.ResponseType.OK)
        ok_btn.get_style_context().add_class("suggested-action")
        try:
            err_dlg.run()
        finally:
            err_dlg.destroy()

    def _on_try_game_vibration(self) -> None:
        pct = self.draft_rumble_scale
        if pct <= 0:
            self.status_label.set_text("Game vibration is off. Action set feedback still works.")
            return
        power = (32767 * pct) // 100
        player = self.owner._selected_parent_player()
        if not self.owner._trigger_rumble(player, power, power, 180):
            self.status_label.set_text("Connect a controller that supports vibration to try this.")
            return
        self.status_label.set_text(f"Sample game vibration at {pct}% strength.")

    def _on_try_battery(self) -> None:
        if self.draft_battery_alert <= 0:
            return
        parent_win = self.owner.parent if isinstance(self.owner.parent, Gtk.Window) else self.dialog
        self.preview_presenter.show(battery_notice(self.draft_battery_alert), parent=parent_win)
        self.status_label.set_text("Sample alert. The real one appears while playing on battery power.")

    def _on_try_switch(self, enabled: bool) -> None:
        if not self.current_layer_key:
            return
        cfg = self.draft_sets[self.current_layer_key]
        display_name = self.layer_labels[self.current_layer_key]
        cue = build_layer_cue(cfg, display_name, enabled)

        parent_win = self.owner.parent if isinstance(self.owner.parent, Gtk.Window) else self.dialog
        self.preview_presenter.show(cue.notice, parent=parent_win)

        notes: list[str] = []
        if cue.sound:
            err = self.owner._preview_sound(cue.audio_id, cue.enabled)
            if err:
                notes.append(err)
        if cue.strength_pct > 0:
            low, high = cue.motors()
            player = self.owner._selected_parent_player()
            if not self.owner._trigger_rumble(player, low, high, cue.duration_ms):
                notes.append("Connect a controller that supports vibration.")

        if notes:
            self.status_label.set_text(" ".join(notes))
        elif cue.strength_pct == 0 and not cue.sound and cue.notice.corner == NOTICE_OFF:
            self.status_label.set_text("All feedback is off for this switch.")
        else:
            self.status_label.set_text("Preview only. Choose Use settings to apply.")

    def run_modal(self) -> bool:
        try:
            response = self.dialog.run()
            accepted = response == Gtk.ResponseType.OK
            if accepted:
                self.owner._apply_dialog_settings(
                    game_key=self.game_key,
                    draft_sets=self.draft_sets,
                    battery_alert=self.draft_battery_alert,
                    new_rumble_scale=self.draft_rumble_scale,
                    old_rumble_scale=self.initial_rumble_scale,
                )
            return accepted
        finally:
            self.preview_presenter.close()
            self.dialog.destroy()


# ---------------------------------------------------------------------------
# Per-player runtime session tracking & main Feedback controller
# ---------------------------------------------------------------------------

@dataclass
class _PlayerSessionState:
    seen: bool = False
    game_key: str = ""
    layer_key: str = ""
    layer_label: str = "Base controls"
    testing: bool = False
    battery: int = -1
    battery_threshold: int = 0
    battery_warned: bool = False


class Feedback:
    """Linux GTK3 feedback and alerts manager with Windows standalone parity."""

    def __init__(
        self,
        parent: Any,
        config_dir: Path,
        icon_path: Path,
        rumble: Callable[[int, int, int, int], Any] | None,
        *,
        audio_player: Callable[[bytes, threading.Event], None] | None = None,
        wayland_detector: Callable[[], bool] | None = None,
        dbus_notifier: Callable[..., int] | None = None,
    ) -> None:
        self.parent = parent
        self.config_dir = Path(config_dir)
        self.icon_path = Path(icon_path)
        self._rumble_cb = rumble

        self._lock = threading.RLock()
        self._closed = False

        self._config_file = self.config_dir / "feedback.json"
        self._config_mtime_ns: int | None = None
        self._battery_alert = 0
        self._profiles: dict[str, dict[str, LayerFeedbackConfig]] = {}

        self._store = _SoundStore(self.config_dir)
        self._audio = _CoalescingAudioPlayer(self._store, play_fn=audio_player)
        wayland_fallback = _WaylandNotificationFallback(self.icon_path, dbus_caller=dbus_notifier)
        self._presenter = _NoticePresenter(
            self.icon_path,
            wayland_detector=wayland_detector,
            wayland_notifier=wayland_fallback,
        )

        self._players: dict[int, _PlayerSessionState] = {}
        self._load_config()

    # ------------------------------------------------------------------
    # Properties & Inspection Helpers
    # ------------------------------------------------------------------

    @property
    def battery_alert(self) -> int:
        with self._lock:
            self._reload_if_changed_locked()
            return self._battery_alert

    def layer_config(self, game_id: str, layer: str) -> LayerFeedbackConfig:
        gkey = normalize_game_key(game_id)
        lkey = normalize_layer_key(layer)
        if not lkey:
            return LayerFeedbackConfig()
        with self._lock:
            self._reload_if_changed_locked()
            return self._profiles.get(gkey, {}).get(lkey, LayerFeedbackConfig()).clone()

    def import_sound(self, wav_path: Path | str) -> str:
        """Validate, sanitize, and store a local PCM WAV file under ``config_dir / 'sounds'``."""
        return self._store.import_wav(wav_path)

    # ------------------------------------------------------------------
    # Configuration Persistence
    # ------------------------------------------------------------------

    def _reload_if_changed_locked(self) -> None:
        try:
            if not self._config_file.exists():
                if self._config_mtime_ns is not None:
                    self._battery_alert = 0
                    self._profiles = {}
                    self._config_mtime_ns = None
                return
            mtime_ns = self._config_file.stat().st_mtime_ns
        except OSError:
            return
        if mtime_ns != self._config_mtime_ns:
            self._load_config_locked()

    def _load_config(self) -> None:
        with self._lock:
            self._load_config_locked()

    def _load_config_locked(self) -> None:
        self._battery_alert = 0
        self._profiles = {}
        self._config_mtime_ns = None
        if not self._config_file.exists():
            return
        try:
            raw = _read_local_regular_file(self._config_file.resolve(strict=False), MAX_CONFIG_BYTES)
            doc = json.loads(raw.decode("utf-8"))
        except (FeedbackAudioError, OSError, UnicodeDecodeError, json.JSONDecodeError, ValueError):
            return
        if not isinstance(doc, Mapping):
            return

        bat = doc.get("battery_alert", 0)
        if isinstance(bat, int) and not isinstance(bat, bool) and bat in BATTERY_THRESHOLDS:
            self._battery_alert = bat

        raw_profiles = doc.get("profiles")
        if isinstance(raw_profiles, Mapping):
            for raw_gid, raw_layers in raw_profiles.items():
                if not isinstance(raw_gid, str) or not isinstance(raw_layers, Mapping):
                    continue
                gkey = normalize_game_key(raw_gid)
                layer_map = self._profiles.setdefault(gkey, {})
                for raw_lname, raw_cfg in raw_layers.items():
                    if not isinstance(raw_lname, str):
                        continue
                    lkey = normalize_layer_key(raw_lname)
                    if not lkey:
                        continue
                    cfg = LayerFeedbackConfig.from_dict(raw_cfg)
                    if not cfg.is_default():
                        layer_map[lkey] = cfg
                if not layer_map:
                    self._profiles.pop(gkey, None)

        try:
            self._config_mtime_ns = self._config_file.stat().st_mtime_ns
        except OSError:
            self._config_mtime_ns = None

    def _save_config_locked(self) -> None:
        profiles_out: dict[str, dict[str, Any]] = {}
        for gkey in sorted(self._profiles):
            layers_out: dict[str, Any] = {}
            for lkey in sorted(self._profiles[gkey]):
                cfg = self._profiles[gkey][lkey].clone().sanitize()
                if not cfg.is_default():
                    layers_out[lkey] = cfg.to_dict()
            if layers_out:
                profiles_out[gkey] = layers_out

        payload = json.dumps(
            {
                "version": 1,
                "battery_alert": self._battery_alert,
                "profiles": profiles_out,
            },
            indent=2,
            sort_keys=True,
        ).encode("utf-8") + b"\n"

        _write_atomic_bytes(self._config_file, payload)
        try:
            self._config_mtime_ns = self._config_file.stat().st_mtime_ns
        except OSError:
            self._config_mtime_ns = None

    # ------------------------------------------------------------------
    # Parent Draft & Rumble Bridge
    # ------------------------------------------------------------------

    def _read_parent_rumble_scale(self) -> int:
        draft = getattr(self.parent, "draft", None)
        data = getattr(draft, "data", None)
        if isinstance(data, Mapping):
            general = data.get("general")
            if isinstance(general, Mapping) and "rumble_scale" in general:
                try:
                    return max(0, min(100, int(str(general["rumble_scale"]).strip())))
                except (TypeError, ValueError):
                    pass
        return 100

    def _write_parent_rumble_scale(self, new_scale: int, old_scale: int) -> None:
        clamped = max(0, min(100, int(new_scale)))
        draft = getattr(self.parent, "draft", None)
        data = getattr(draft, "data", None)
        if not isinstance(data, dict):
            return
        general = data.setdefault("general", {})
        if not isinstance(general, dict):
            return
        prev_str = str(general.get("rumble_scale", old_scale)).strip()
        new_str = str(clamped)
        if prev_str != new_str or int(new_scale) != int(old_scale):
            general["rumble_scale"] = new_str
            changed_fn = getattr(self.parent, "changed", None)
            if callable(changed_fn):
                changed_fn()

    def _selected_parent_player(self) -> int:
        state = getattr(self.parent, "state", None)
        if isinstance(state, Mapping):
            try:
                p = int(state.get("player", 1))
                if p >= 1:
                    return p
            except (TypeError, ValueError):
                pass
        return 1

    def _trigger_rumble(self, player: int, low: int, high: int, ms: int) -> bool:
        if self._closed or self._rumble_cb is None:
            return False
        p = max(1, int(player))
        lo = max(0, min(65535, int(low)))
        hi = max(0, min(65535, int(high)))
        dur = max(1, int(ms))
        try:
            res = self._rumble_cb(p, lo, hi, dur)
        except Exception:
            return False
        return res is not False

    def _play_sound(self, audio_id: str, enabled: bool) -> None:
        if self._closed:
            return
        self._audio.queue(_AudioCue(sound_id=audio_id, enabled=enabled))

    def _preview_sound(self, audio_id: str, enabled: bool) -> str | None:
        if self._closed:
            return None
        preloaded: bytes | None = None
        if audio_id:
            try:
                preloaded = self._store.load_playback_wav(audio_id)
            except FeedbackAudioError as exc:
                return str(exc)
        self._audio.queue(_AudioCue(sound_id=audio_id, enabled=enabled, preloaded_wav=preloaded))
        return None

    def _dispatch_notice(self, notice: NoticeInfo) -> None:
        if self._closed:
            return
        if notice.corner == NOTICE_OFF and not self._presenter.set_banner.visible:
            return
        parent_win = self.parent if isinstance(self.parent, Gtk.Window) else None
        if threading.current_thread() is threading.main_thread():
            self._presenter.show(notice, parent=parent_win)
        else:
            GLib.idle_add(self._idle_show_notice, notice, parent_win)

    def _idle_show_notice(self, notice: NoticeInfo, parent_win: Gtk.Window | None) -> bool:
        if not self._closed:
            self._presenter.show(notice, parent=parent_win)
        return False

    # ------------------------------------------------------------------
    # Public API: .configure(), .update(), .reset(), .close()
    # ------------------------------------------------------------------

    def configure(
        self,
        game_id: str,
        layers: list[str],
        *,
        _wav_chooser: Callable[[Gtk.Window], Path | None] | None = None,
        _error_reporter: Callable[[Gtk.Window, str], None] | None = None,
    ) -> bool:
        """Open the modal Vibration & alerts configuration dialog."""
        if self._closed:
            return False
        with self._lock:
            self._reload_if_changed_locked()
        dlg = _FeedbackDialog(
            self,
            game_id,
            layers,
            wav_chooser=_wav_chooser,
            error_reporter=_error_reporter,
        )
        return dlg.run_modal()

    def _apply_dialog_settings(
        self,
        *,
        game_key: str,
        draft_sets: Mapping[str, LayerFeedbackConfig],
        battery_alert: int,
        new_rumble_scale: int,
        old_rumble_scale: int,
    ) -> None:
        clean_battery = battery_alert if battery_alert in BATTERY_THRESHOLDS else 0
        with self._lock:
            self._reload_if_changed_locked()
            threshold_changed = clean_battery != self._battery_alert
            self._battery_alert = clean_battery

            prof_layers = dict(self._profiles.get(game_key, {}))
            for lkey, cfg in draft_sets.items():
                clean_cfg = cfg.clone().sanitize()
                if clean_cfg.is_default():
                    prof_layers.pop(lkey, None)
                else:
                    prof_layers[lkey] = clean_cfg
            if prof_layers:
                self._profiles[game_key] = prof_layers
            else:
                self._profiles.pop(game_key, None)

            if threshold_changed:
                for pstate in self._players.values():
                    pstate.battery_threshold = clean_battery
                    pstate.battery_warned = False

            self._save_config_locked()

        self._write_parent_rumble_scale(new_rumble_scale, old_rumble_scale)

    def update(
        self,
        player: int,
        game_id: str,
        layer: str,
        battery: int,
        testing: bool = False,
    ) -> None:
        """Handle a live gameplay or Test mode state snapshot for 1-based ``player``."""
        if self._closed:
            return
        try:
            slot = int(player)
        except (TypeError, ValueError):
            return
        if slot < 1:
            return

        gkey = normalize_game_key(game_id)
        lkey = normalize_layer_key(layer)
        llabel = format_layer_label(layer)
        is_testing = bool(testing)
        try:
            bat = int(battery)
        except (TypeError, ValueError):
            bat = -1
        if bat < 0 or bat > 100:
            bat = -1

        switch_cue: SwitchCue | None = None
        low_battery_notice: NoticeInfo | None = None

        with self._lock:
            if self._closed:
                return
            self._reload_if_changed_locked()
            threshold = self._battery_alert
            state = self._players.get(slot)
            if state is None:
                state = _PlayerSessionState(battery_threshold=threshold)
                self._players[slot] = state

            if state.battery_threshold != threshold:
                state.battery_threshold = threshold
                state.battery_warned = False

            # First update for this player in the current session is always silent.
            if not state.seen:
                state.seen = True
                state.game_key = gkey
                state.layer_key = lkey
                state.layer_label = llabel
                state.testing = is_testing
                state.battery = bat
                return

            state.battery = bat

            # Re-baseline layer silently if active game profile or test mode switched
            if state.game_key != gkey or state.testing != is_testing:
                state.game_key = gkey
                state.testing = is_testing
                state.layer_key = lkey
                state.layer_label = llabel
            elif state.layer_key != lkey:
                prev_key = state.layer_key
                prev_label = state.layer_label
                state.layer_key = lkey
                state.layer_label = llabel

                # Direct set-to-set announces destination once; return to Base uses previous set's off cue
                target_key = lkey if lkey else prev_key
                target_label = llabel if lkey else prev_label
                cfg = self._profiles.get(gkey, {}).get(target_key, LayerFeedbackConfig())
                cue = build_layer_cue(cfg, target_label, enabled=bool(lkey))
                if len(self._players) > 1 and cue.notice.corner != NOTICE_OFF:
                    cue = SwitchCue(
                        notice=NoticeInfo(
                            text=f"Pad {slot}  ·  {cue.notice.text}",
                            corner=cue.notice.corner,
                            state=cue.notice.state,
                        ),
                        sound=cue.sound,
                        strength_pct=cue.strength_pct,
                        balance=cue.balance,
                        duration_ms=cue.duration_ms,
                    )
                switch_cue = cue

            # Low-battery alert with hysteresis (gameplay only, matching standalone/battery.go)
            if bat < 0:
                state.battery_warned = False
            else:
                if threshold > 0 and bat >= min(100, threshold + 5):
                    state.battery_warned = False
                if (
                    not is_testing
                    and threshold > 0
                    and not state.battery_warned
                    and 0 <= bat < 100
                    and bat <= threshold
                ):
                    state.battery_warned = True
                    low_battery_notice = self._build_battery_notice_locked(slot, bat, threshold)

        if switch_cue is not None:
            self._dispatch_notice(switch_cue.notice)
            if switch_cue.sound:
                self._play_sound(switch_cue.audio_id, switch_cue.enabled)
            if switch_cue.strength_pct > 0:
                low, high = switch_cue.motors()
                self._trigger_rumble(slot, low, high, switch_cue.duration_ms)

        if low_battery_notice is not None:
            self._dispatch_notice(low_battery_notice)

    def _build_battery_notice_locked(self, slot: int, bat: int, threshold: int) -> NoticeInfo:
        if len(self._players) <= 1:
            return battery_notice(bat)
        low_pads: list[int] = []
        lowest = 100
        for p_num in sorted(self._players):
            pst = self._players[p_num]
            if 0 <= pst.battery < 100 and pst.battery <= threshold:
                low_pads.append(p_num)
                lowest = min(lowest, pst.battery)
        if len(low_pads) <= 1:
            pad_id = low_pads[0] if low_pads else slot
            pct = lowest if low_pads else bat
            return NoticeInfo(text=f"Pad {pad_id}  ·  {pct}% left", corner=0, state="battery")
        pads_str = ", ".join(str(p) for p in low_pads)
        return NoticeInfo(text=f"Pads {pads_str}  ·  {threshold}% or less", corner=0, state="battery")

    def reset(self) -> None:
        """Reset per-player session baselines and hide active transient overlays."""
        if self._closed:
            return
        with self._lock:
            self._players.clear()
        if threading.current_thread() is threading.main_thread():
            self._presenter.hide_all()
        else:
            GLib.idle_add(self._idle_hide_all)

    def _idle_hide_all(self) -> bool:
        if not self._closed:
            self._presenter.hide_all()
        return False

    def close(self) -> None:
        """Stop audio workers, cancel timers, and destroy overlay windows."""
        with self._lock:
            if self._closed:
                return
            self._closed = True
            self._players.clear()
        self._audio.close()
        if threading.current_thread() is threading.main_thread():
            self._presenter.close()
        else:
            GLib.idle_add(self._idle_close_presenter)

    def _idle_close_presenter(self) -> bool:
        self._presenter.close()
        return False

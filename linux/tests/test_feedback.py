"""Isolated unit and GTK3 Xvfb tests for linux/gui/feedback.py.

Never touches real user directories ($HOME, $XDG_CONFIG_HOME), host audio
devices, or host desktop notification daemons.

Run headless under Xvfb:
    PYTHONDONTWRITEBYTECODE=1 GDK_BACKEND=x11 xvfb-run -a python3 -m unittest linux/tests/test_feedback.py -v
"""

from __future__ import annotations

import math
import os
from pathlib import Path
import struct
import sys
import tempfile
import threading
import time
import unittest
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
LINUX_GUI_DIR = REPO_ROOT / "linux" / "gui"
REAL_ICON_PATH = REPO_ROOT / "assets" / "logo" / "padrelay-256.png"

if str(LINUX_GUI_DIR) not in sys.path:
    sys.path.insert(0, str(LINUX_GUI_DIR))

import cairo  # noqa: E402
import gi  # noqa: E402

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

import feedback  # noqa: E402
from feedback import (  # noqa: E402
    BATTERY_NOTICE_DURATION_MS,
    BUILTIN_SOUND,
    Feedback,
    FeedbackAudioError,
    HAPTIC_BALANCES,
    HAPTIC_PRESETS,
    LayerFeedbackConfig,
    MAX_FEEDBACK_BYTES,
    NOTICE_OFF,
    NoticeInfo,
    PULSE_STRENGTHS,
    SET_NOTICE_DURATION_MS,
    _CoalescingAudioPlayer,
    _FeedbackDialog,
    _OverlayBanner,
    _SoundStore,
    battery_notice,
    build_layer_cue,
    clean_feedback_wav,
    compute_overlay_bounds,
    decode_vibration,
    encode_vibration,
    feedback_chime,
    feedback_sound_id,
    is_wayland_display,
    match_haptic_preset,
    new_feedback_wav,
    valid_feedback_sound,
)


def _has_gtk_display() -> bool:
    if not (os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY")):
        return False
    try:
        ok, _ = Gtk.init_check([])
        return bool(ok)
    except Exception:
        return False


def _pump_gtk_events() -> None:
    while Gtk.events_pending():
        Gtk.main_iteration_do(False)


class _DummyDraft:
    def __init__(self, rumble_scale: str = "100", layer: str = "") -> None:
        self.data: dict[str, dict[str, str]] = {
            "general": {"name": "Synthetic Profile", "rumble_scale": rumble_scale}
        }
        self.layer = layer


class _MockEditorWindow(Gtk.Window):
    def __init__(self, rumble_scale: str = "100", layer: str = "", player: int = 1) -> None:
        super().__init__(type=Gtk.WindowType.TOPLEVEL, title="Mock PadRelay Editor")
        self.draft = _DummyDraft(rumble_scale=rumble_scale, layer=layer)
        self.state: dict[str, Any] = {"player": player, "players": 1}
        self.changed_calls = 0

    def changed(self) -> None:
        self.changed_calls += 1


class TestHapticPresetsAndMotorBalance(unittest.TestCase):
    def test_legacy_directional_balance_and_all_motor_balances(self) -> None:
        # Legacy Vibration values 1..3 keep Auto (on / off) directional balance.
        for strength_idx in range(1, len(PULSE_STRENGTHS)):
            power = (65535 * PULSE_STRENGTHS[strength_idx]) // 100
            cfg = LayerFeedbackConfig(vibration=strength_idx)
            on_low, on_high = build_layer_cue(cfg, "Aim", True).motors()
            off_low, off_high = build_layer_cue(cfg, "Aim", False).motors()
            self.assertEqual((on_low, on_high), (power // 2, power))
            self.assertEqual((off_low, off_high), (power, power // 2))

        # All 6 motor balances encode in tens digit and produce exact 0..65535 outputs.
        medium = (65535 * PULSE_STRENGTHS[2]) // 100
        forty = (medium * 40) // 100
        expected = [
            (medium // 2, medium),  # 0: Auto (on / off) - active
            (medium, medium),       # 1: Even (both)
            (medium, 0),            # 2: Left only (heavy)
            (medium, forty),        # 3: More left
            (forty, medium),        # 4: More right
            (0, medium),            # 5: Right only (crisp)
        ]
        for bal_idx, want_motors in enumerate(expected):
            code = encode_vibration(2, bal_idx)
            s_idx, b_idx, ok = decode_vibration(code)
            self.assertTrue(ok)
            self.assertEqual((s_idx, b_idx), (2, bal_idx))
            cfg = LayerFeedbackConfig(vibration=code, pulse_ms=60).sanitize()
            self.assertEqual(cfg.vibration, code)
            low, high = build_layer_cue(cfg, "Drive", True).motors()
            self.assertEqual((low, high), want_motors)
            self.assertTrue(0 <= low <= 65535 and 0 <= high <= 65535)

    def test_invalid_vibration_codes_and_preset_matching(self) -> None:
        for bad in (-1, 4, 10, 14, 20, 60, 61, 99, True):
            _, _, ok = decode_vibration(bad)  # type: ignore[arg-type]
            self.assertFalse(ok, f"accepted invalid vibration {bad!r}")
            sanitized = LayerFeedbackConfig(vibration=bad, pulse_ms=42).sanitize()  # type: ignore[arg-type]
            self.assertEqual(sanitized.vibration, 0)
            self.assertEqual(sanitized.pulse_ms, 0)

        for idx, preset in enumerate(HAPTIC_PRESETS):
            vib = encode_vibration(preset.strength, preset.balance)
            self.assertEqual(match_haptic_preset(vib, preset.pulse_ms), idx)

        # Custom combination (Medium + More left + 60 ms) returns -1
        self.assertEqual(match_haptic_preset(encode_vibration(2, 3), 60), -1)


class TestWavSanitizerChimeAndCoalescingAudio(unittest.TestCase):
    def test_builtin_chime_acoustics_and_canonical_format(self) -> None:
        rate = 44100
        for enabled in (True, False):
            wave = feedback_chime(enabled)
            self.assertEqual(clean_feedback_wav(wave), wave)
            frames = (len(wave) - 44) // 2
            self.assertEqual(frames, (rate * 18) // 100)

            def sample(i: int) -> float:
                return struct.unpack_from("<h", wave, 44 + 2 * i)[0] / 32768.0

            self.assertEqual(sample(0), 0.0)
            self.assertEqual(sample(frames - 1), 0.0)

            peak = 0.0
            sq_sum = 0.0
            for i in range(frames):
                x = sample(i)
                peak = max(peak, abs(x))
                sq_sum += x * x
            rms_db = 10.0 * math.log10(sq_sum / frames)
            self.assertLessEqual(peak, 0.22)
            self.assertGreaterEqual(rms_db, -30.0)
            self.assertLessEqual(rms_db, -20.0)

            def energy(start_ms: int, hz: float) -> float:
                sx = sy = 0.0
                for idx in range((start_ms * rate) // 1000, ((start_ms + 40) * rate) // 1000):
                    angle = 2.0 * math.pi * hz * idx / rate
                    s_val = sample(idx)
                    sx += math.sin(angle) * s_val
                    sy += math.cos(angle) * s_val
                return math.hypot(sx, sy)

            first_hz, second_hz = (523.25, 783.99) if enabled else (783.99, 523.25)
            self.assertGreater(energy(10, first_hz), 3.0 * energy(10, second_hz))
            self.assertGreater(energy(75, second_hz), 3.0 * energy(75, first_hz))

    def test_wav_decoder_formats_extensible_and_bounds(self) -> None:
        def make_encoded(fmt_code: int, bits: int, payload: bytes) -> bytes:
            buf = bytearray(new_feedback_wav(8000, 1, 0)) + bytearray(payload)
            struct.pack_into("<I", buf, 4, len(buf) - 8)
            struct.pack_into("<H", buf, 20, fmt_code)
            struct.pack_into("<I", buf, 28, 8000 * (bits // 8))
            struct.pack_into("<H", buf, 32, bits // 8)
            struct.pack_into("<H", buf, 34, bits)
            struct.pack_into("<I", buf, 40, len(payload))
            return bytes(buf)

        cases = [
            (make_encoded(1, 8, bytes([0])), -32768),
            (make_encoded(1, 8, bytes([128])), 0),
            (make_encoded(1, 16, bytes([0, 64])), 16384),
            (make_encoded(1, 24, bytes([13, 0, 64])), 16384),
            (make_encoded(1, 32, bytes([99, 8, 0, 128])), -32768),
            (make_encoded(3, 32, bytes([0, 0, 128, 63])), 32767),
        ]
        for raw_in, want_sample in cases:
            cleaned = clean_feedback_wav(raw_in)
            self.assertEqual(len(cleaned), 46)
            got_sample = struct.unpack_from("<h", cleaned, 44)[0]
            self.assertEqual(got_sample, want_sample)

        # Exact 3.0s 96kHz stereo boundary passes
        boundary = bytes(new_feedback_wav(96000, 2, 3 * 96000))
        self.assertEqual(clean_feedback_wav(boundary), boundary)

        # WAVE_FORMAT_EXTENSIBLE stereo 48kHz converts to canonical 44-byte PCM WAV
        pcm = bytes(new_feedback_wav(48000, 2, 100))
        ext = bytearray(pcm[:36])
        ext += b"\x16\x00\x10\x00\x03\x00\x00\x00\x01\x00\x00\x00\x00\x00\x10\x00\x80\x00\x00\xaa\x00\x38\x9b\x71"
        ext += pcm[36:]
        struct.pack_into("<I", ext, 4, len(ext) - 8)
        struct.pack_into("<I", ext, 16, 40)
        struct.pack_into("<H", ext, 20, 0xFFFE)
        self.assertEqual(clean_feedback_wav(bytes(ext)), pcm)

        # Corrupt extensible GUID is rejected
        ext[59] = 0
        with self.assertRaises(FeedbackAudioError):
            clean_feedback_wav(bytes(ext))

        # Invalid WAVs: empty, oversized, 0 frames, >3s, bad rates, 3 channels, misaligned, NaN/Inf, ADPCM
        bad_size = bytearray(new_feedback_wav(44100, 1, 12))
        struct.pack_into("<I", bad_size, 40, 0xFFFFFFFF)
        bad_inputs = [
            b"",
            bytes(bad_size),
            bytes(MAX_FEEDBACK_BYTES + 1),
            bytes(new_feedback_wav(44100, 2, 0)),
            bytes(new_feedback_wav(8000, 2, 24001)),
            bytes(new_feedback_wav(7999, 1, 30)),
            bytes(new_feedback_wav(96001, 1, 30)),
            bytes(new_feedback_wav(48000, 3, 30)),
            make_encoded(1, 24, bytes([0, 1])),
            make_encoded(3, 32, struct.pack("<f", float("inf"))),
            make_encoded(3, 32, struct.pack("<f", float("nan"))),
            make_encoded(17, 16, bytes([0, 0])),
        ]
        for idx, raw_bad in enumerate(bad_inputs):
            with self.assertRaises(FeedbackAudioError, msg=f"accepted bad WAV #{idx}"):
                clean_feedback_wav(raw_bad)

    def test_sound_import_headroom_tamper_detection_and_local_file_safety(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cfg_dir = root / "config"
            store = _SoundStore(cfg_dir)

            wave = feedback_chime(True)
            # Inject odd-length JUNK metadata chunk with pad byte; import must strip it
            with_junk = bytearray(wave[:12]) + b"JUNK\x03\x00\x00\x00abc\x00" + bytearray(wave[12:])
            struct.pack_into("<I", with_junk, 4, len(with_junk) - 8)

            src_file = root / "Bell_Alert.WAV"
            src_file.write_bytes(bytes(with_junk))

            sound_id = store.import_wav(src_file)
            self.assertEqual(sound_id, feedback_sound_id(wave))
            self.assertTrue(valid_feedback_sound(sound_id))
            self.assertEqual(store.sound_name(sound_id), "Bell_Alert.WAV")

            # Repeat import is idempotent; deleting source leaves stored clean PCM intact
            self.assertEqual(store.import_wav(src_file), sound_id)
            src_file.unlink()

            stored_wav_path = cfg_dir / "sounds" / f"{sound_id}.wav"
            self.assertEqual(stored_wav_path.read_bytes(), wave)

            # Playback copy applies -6 dB headroom once without mutating stored copy
            playback = store.load_playback_wav(sound_id)
            self.assertEqual(len(playback), len(wave))
            for off in range(44, len(wave), 2):
                orig_s = struct.unpack_from("<h", wave, off)[0]
                play_s = struct.unpack_from("<h", playback, off)[0]
                self.assertEqual(play_s, int(orig_s / 2))

            # Tampering with stored file invalidates digest check
            stored_wav_path.write_bytes(feedback_chime(False))
            with self.assertRaises(FeedbackAudioError):
                store.load_playback_wav(sound_id)

            # Reject unsafe paths: relative, unnormalized '..', wrong suffix, symlink, hardlink
            fresh_cfg = root / "untouched_cfg"
            fresh_store = _SoundStore(fresh_cfg)
            valid_src = root / "sample.wav"
            valid_src.write_bytes(wave)

            bad_paths: list[Path | str] = [
                "relative.wav",
                str(valid_src) + ".exe",
                f"{root}/sub/../sample.wav",
                str(valid_src) + "\x00.wav",
            ]
            sym_path = root / "symlink.wav"
            try:
                os.symlink(valid_src, sym_path)
                bad_paths.append(sym_path)
            except OSError:
                pass
            hard_path = root / "hardlink.wav"
            try:
                os.link(valid_src, hard_path)
                bad_paths.append(hard_path)
            except OSError:
                pass

            for candidate in bad_paths:
                with self.assertRaises(FeedbackAudioError, msg=f"accepted unsafe path {candidate!r}"):
                    fresh_store.import_wav(candidate)
            # Unlink extra hardlink so valid_src returns to nlink == 1
            hard_path.unlink(missing_ok=True)
            self.assertFalse(fresh_cfg.exists(), "failed imports must not create sound directories")

            for bad_id in ("file.wav", "a" * 63, "A" * 64, "z" * 64, "a" * 63 + "\x00"):
                self.assertFalse(valid_feedback_sound(bad_id))

    def test_coalescing_audio_worker_replaces_stale_backlog(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            store = _SoundStore(Path(tmp) / "cfg")
            heard: list[bytes] = []
            first_started = threading.Event()
            release_first = threading.Event()
            second_done = threading.Event()

            def fake_play(wave: bytes, _cancel_ev: threading.Event) -> None:
                heard.append(wave)
                if len(heard) == 1:
                    first_started.set()
                    release_first.wait(timeout=3.0)
                elif len(heard) == 2:
                    second_done.set()

            player = _CoalescingAudioPlayer(store, play_fn=fake_play)
            try:
                player.queue(feedback._AudioCue(sound_id="", enabled=True))
                self.assertTrue(first_started.wait(timeout=3.0))
                self.assertEqual(heard[0], feedback_chime(True))

                # Queue 500 intermediate cues while first cue is blocked; only the final cue may play next
                for _ in range(500):
                    player.queue(feedback._AudioCue(sound_id="", enabled=True))
                player.queue(feedback._AudioCue(sound_id="missing_fallback", enabled=False))

                release_first.set()
                self.assertTrue(second_done.wait(timeout=3.0))
                time.sleep(0.05)
                self.assertEqual(len(heard), 2)
                self.assertEqual(heard[1], feedback_chime(False))
            finally:
                release_first.set()
                player.close()

    def test_linux_cli_audio_backends_memfd_fallback_and_preemption(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bin_dir = root / "fake_bin"
            bin_dir.mkdir()
            store = _SoundStore(root / "cfg")

            pw_out = root / "pw_captured.wav"
            aplay_out = root / "aplay_captured.pcm"

            # 1. Fake pw-play reads & seeks the /proc/self/fd/<memfd> WAV argument
            fake_pw = bin_dir / "pw-play"
            fake_pw.write_text(
                f"#!{sys.executable}\n"
                "import pathlib, sys\n"
                "with open(sys.argv[-1], 'rb') as f:\n"
                "    head = f.read(4)\n"
                "    f.seek(0)\n"
                "    data = f.read()\n"
                "assert head == b'RIFF'\n"
                f"pathlib.Path({str(pw_out)!r}).write_bytes(data)\n",
                encoding="utf-8",
            )
            fake_pw.chmod(0o755)

            orig_path = os.environ.get("PATH", "")
            os.environ["PATH"] = f"{bin_dir}:{orig_path}"
            player = _CoalescingAudioPlayer(store)
            try:
                cancel_ev = threading.Event()
                chime = feedback_chime(True)
                player._play_linux_wav(chime, cancel_ev)
                if hasattr(os, "memfd_create"):
                    self.assertTrue(pw_out.is_file())
                    self.assertEqual(pw_out.read_bytes(), chime)

                # 2. If pw-play exits non-zero (e.g. daemon down), falls back to aplay raw S16_LE stdin
                fake_pw.write_text(f"#!{sys.executable}\nimport sys; sys.exit(1)\n", encoding="utf-8")
                fake_pw.chmod(0o755)
                fake_aplay = bin_dir / "aplay"
                fake_aplay.write_text(
                    f"#!{sys.executable}\n"
                    "import pathlib, sys\n"
                    f"pathlib.Path({str(aplay_out)!r}).write_bytes(sys.stdin.buffer.read())\n",
                    encoding="utf-8",
                )
                fake_aplay.chmod(0o755)
                # Ensure paplay does not intercept before aplay in this test
                fake_paplay = bin_dir / "paplay"
                fake_paplay.write_text(f"#!{sys.executable}\nimport sys; sys.exit(1)\n", encoding="utf-8")
                fake_paplay.chmod(0o755)

                player._play_linux_wav(chime, cancel_ev)
                self.assertTrue(aplay_out.is_file())
                self.assertEqual(aplay_out.read_bytes(), chime[44:])
            finally:
                player.close()
                os.environ["PATH"] = orig_path


class TestFeedbackRuntimeUpdatesResetAndBattery(unittest.TestCase):
    def test_first_update_silent_and_destination_following_transitions(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            cfg_dir = Path(tmp) / "cfg"
            rumbles: list[tuple[int, int, int, int]] = []
            sounds: list[bytes] = []
            sound_ev = threading.Event()
            notifications: list[dict[str, Any]] = []

            def record_sound(wave: bytes, _cancel: threading.Event) -> None:
                sounds.append(wave)
                sound_ev.set()

            def record_dbus(**kwargs: Any) -> int:
                notifications.append(kwargs)
                return len(notifications)

            fb = Feedback(
                None,
                cfg_dir,
                REAL_ICON_PATH,
                lambda p, lo, hi, ms: rumbles.append((p, lo, hi, ms)),
                audio_player=record_sound,
                wayland_detector=lambda: True,
                dbus_notifier=record_dbus,
            )
            self.addCleanup(fb.close)

            # Import a custom off-sound for 'driving'
            custom_wav = Path(tmp) / "off_tone.wav"
            raw_tone = new_feedback_wav(16000, 1, 400)
            for i in range(400):
                struct.pack_into("<h", raw_tone, 44 + 2 * i, 8000 if (i % 20 < 10) else -8000)
            custom_wav.write_bytes(bytes(raw_tone))
            custom_id = fb.import_sound(custom_wav)

            fb._apply_dialog_settings(
                game_key="cyberpunk",
                draft_sets={
                    "driving": LayerFeedbackConfig(
                        notice=0,
                        vibration=encode_vibration(1, 0),  # Light + Auto
                        pulse_ms=0,                        # Standard 120 ms
                        on_sound=BUILTIN_SOUND,
                        off_sound=custom_id,
                    ),
                    "camera": LayerFeedbackConfig(
                        notice=2,
                        vibration=encode_vibration(3, 5),  # Strong + Right only (crisp)
                        pulse_ms=220,
                        on_sound=BUILTIN_SOUND,
                        off_sound="",
                    ),
                    "mute": LayerFeedbackConfig(
                        notice=NOTICE_OFF,
                        vibration=0,
                        pulse_ms=0,
                        on_sound="",
                        off_sound="",
                    ),
                },
                battery_alert=20,
                new_rumble_scale=100,
                old_rumble_scale=100,
            )

            # 1. FIRST UPDATE MUST BE COMPLETELY SILENT even with active set & low battery!
            fb.update(1, "cyberpunk", "driving", 12, testing=False)
            time.sleep(0.03)
            self.assertEqual(rumbles, [])
            self.assertEqual(sounds, [])
            self.assertEqual(notifications, [])

            # Reset and start a normal session from Base controls at 85% battery
            fb.reset()
            fb.update(1, "cyberpunk", "Base controls", 85, testing=False)
            self.assertEqual((rumbles, sounds, notifications), ([], [], []))

            # 2. Switch Base -> Driving
            sound_ev.clear()
            fb.update(1, "cyberpunk", "driving", 85, testing=False)
            self.assertTrue(sound_ev.wait(timeout=2.0))
            light_power = (65535 * 25) // 100
            self.assertEqual(rumbles, [(1, light_power // 2, light_power, 120)])
            self.assertEqual(sounds[-1], feedback_chime(True))
            self.assertEqual(len(notifications), 1)
            self.assertEqual(notifications[-1]["summary"], "PadRelay  ·  Active")
            self.assertEqual(notifications[-1]["body"], "Driving")

            # Repeated heartbeat in same layer is silent
            fb.update(1, "cyberpunk", "driving", 85, testing=False)
            self.assertEqual(len(rumbles), 1)
            self.assertEqual(len(notifications), 1)

            # 3. Direct switch Driving -> Camera announces Camera once (no intermediate Base cue)
            sound_ev.clear()
            fb.update(1, "cyberpunk", "camera", 85, testing=False)
            self.assertTrue(sound_ev.wait(timeout=2.0))
            strong_power = (65535 * 85) // 100
            self.assertEqual(rumbles[-1], (1, 0, strong_power, 220))
            self.assertEqual(len(rumbles), 2)
            self.assertEqual(notifications[-1]["body"], "Camera")
            self.assertEqual(notifications[-1]["replaces_id"], 1)

            # 4. Switch Camera -> Driving -> Base controls (uses Driving's off_sound & off motor balance)
            sound_ev.clear()
            fb.update(1, "cyberpunk", "driving", 85, testing=False)
            self.assertTrue(sound_ev.wait(timeout=2.0))

            sound_ev.clear()
            fb.update(1, "cyberpunk", "", 85, testing=False)
            self.assertTrue(sound_ev.wait(timeout=2.0))
            self.assertEqual(rumbles[-1], (1, light_power, light_power // 2, 120))
            self.assertEqual(notifications[-1]["summary"], "PadRelay  ·  Restored")
            self.assertEqual(notifications[-1]["body"], "Base controls")
            # Custom off_sound played with -6 dB headroom (amplitude 4000)
            self.assertEqual(struct.unpack_from("<h", sounds[-1], 44)[0], 4000)

            # 5. Opted-out 'mute' set emits zero rumble, zero audio, zero notifications
            prev_counts = (len(rumbles), len(sounds), len(notifications))
            fb.update(1, "cyberpunk", "mute", 85, testing=True)
            fb.update(1, "cyberpunk", "Base controls", 85, testing=True)
            time.sleep(0.03)
            self.assertEqual((len(rumbles), len(sounds), len(notifications)), prev_counts)

    def test_battery_hysteresis_multiplayer_reset_and_close(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            cfg_dir = Path(tmp) / "cfg"
            rumbles: list[tuple[int, int, int, int]] = []
            notifications: list[dict[str, Any]] = []

            fb = Feedback(
                None,
                cfg_dir,
                REAL_ICON_PATH,
                lambda p, lo, hi, ms: rumbles.append((p, lo, hi, ms)),
                audio_player=lambda *_: None,
                wayland_detector=lambda: True,
                dbus_notifier=lambda **kw: (notifications.append(kw), len(notifications))[1],
            )
            fb._apply_dialog_settings(
                game_key="",
                draft_sets={"aim": LayerFeedbackConfig(notice=0, vibration=encode_vibration(2, 1))},
                battery_alert=20,
                new_rumble_scale=100,
                old_rumble_scale=100,
            )

            # Test mode (testing=True) fires layer feedback for Pad 2 (1-based) but suppresses battery alert
            fb.update(2, "", "", 15, testing=True)     # first update for player 2 -> silent
            fb.update(2, "", "aim", 15, testing=True)  # switches layer in Test mode
            med = (65535 * 50) // 100
            self.assertEqual(rumbles, [(2, med, med, 120)])
            self.assertEqual([n["state"] for n in notifications], ["active"])

            # Reset between Test and Gameplay sessions
            fb.reset()
            notifications.clear()
            rumbles.clear()

            # Single-player battery hysteresis sequence (mirrors Windows TestBatteryWarningHysteresis)
            fb.update(1, "", "", 50, testing=False)  # first update silent
            battery_alerts: list[str] = []
            for level in (15, 14, 21, 24, 19, -1, 12, 25, 20, 18):
                before = len(notifications)
                fb.update(1, "", "", level, testing=False)
                if len(notifications) > before:
                    battery_alerts.append(notifications[-1]["body"])
            # 15% alerts once; 21..24 stays latched (< 25); -1 (wired/charging) clears latch so 12% alerts;
            # 25% (>= 20+5) clears latch so 20% alerts; 18% stays latched.
            self.assertEqual(battery_alerts, ["15% remaining", "12% remaining", "20% remaining"])
            self.assertTrue(all(n["expire_timeout"] == BATTERY_NOTICE_DURATION_MS for n in notifications))

            # Multi-player disambiguation for Pads 1 & 2
            fb.reset()
            notifications.clear()
            rumbles.clear()
            fb.update(1, "", "", 18, testing=False)  # p1 initial silent
            fb.update(2, "", "", 80, testing=False)  # p2 initial silent
            fb.update(2, "", "aim", 15, testing=False)  # p2 switches to aim AND drops to 15% while p1 is at 18%
            self.assertEqual(rumbles, [(2, med, med, 120)])
            bodies = [n["body"] for n in notifications]
            self.assertIn("Pad 2  ·  Aim", bodies)
            self.assertIn("Pads 1, 2  ·  20% or less", bodies)

            # Shutdown (.close) is idempotent and suppresses any subsequent updates
            fb.close()
            fb.close()
            count_after_close = len(notifications)
            fb.update(1, "", "aim", 5, testing=False)
            fb.reset()
            self.assertFalse(fb.configure("", ["aim"]))
            self.assertEqual(len(notifications), count_after_close)


@unittest.skipUnless(_has_gtk_display(), "GTK3 display not available (run under xvfb-run)")
class TestGtkOverlayAndWaylandFallback(unittest.TestCase):
    def test_hidpi_branded_overlay_pixels_corners_and_nonfocus_popup(self) -> None:
        # Verify both real PadRelay 256px logo and missing-icon vector fallback at 1x and 2x HiDPI
        for icon in (REAL_ICON_PATH, Path("/nonexistent/padrelay-missing.png")):
            banner = _OverlayBanner(icon)
            try:
                for scale in (1, 2):
                    for notice in (
                        NoticeInfo("Driving", 0, "active"),
                        NoticeInfo("Base controls", 3, "restored"),
                        NoticeInfo("Night drive 🏎 " * 8, 1, "active"),
                        battery_notice(15),
                    ):
                        surf = banner.render_to_surface(notice, scale=scale)
                        px_w = surf.get_width()
                        px_h = surf.get_height()
                        self.assertEqual(px_h, _OverlayBanner.CARD_HEIGHT * scale)
                        self.assertGreaterEqual(px_w, _OverlayBanner.MIN_WIDTH * scale)
                        self.assertLessEqual(px_w, _OverlayBanner.MAX_WIDTH * scale)

                        raw = bytes(surf.get_data())
                        stride = surf.get_stride()
                        # Top-left corner outside rounded border must be transparent (alpha == 0)
                        self.assertEqual(raw[3], 0)
                        # Center pixel inside rounded card must be fully opaque (alpha == 255)
                        cx, cy = px_w // 2, px_h // 2
                        center_alpha = raw[cy * stride + cx * 4 + 3]
                        self.assertEqual(center_alpha, 255)

                        smooth_edge_px = 0
                        accent_px = 0
                        for y in range(px_h):
                            row_off = y * stride
                            for x in range(px_w):
                                off = row_off + x * 4
                                b, g, r, a = raw[off], raw[off + 1], raw[off + 2], raw[off + 3]
                                if 0 < a < 255:
                                    smooth_edge_px += 1
                                # Detect PadRelay coral (#ff705f / #ff8f7f) or live mint (#68e7bc)
                                if a >= 240 and ((r > 195 and g < 160 and b < 150) or (g > 195 and b > 155 and r < 140)):
                                    accent_px += 1
                        self.assertGreater(smooth_edge_px, 15 * scale)
                        self.assertGreater(accent_px, 40 * scale)
            finally:
                banner.close()

        # Verify 4-corner workarea placement (including multi-monitor negative offsets & battery y-offset)
        work = Gdk.Rectangle()
        work.x, work.y, work.width, work.height = -1920, -1080, 1920, 1040
        self.assertEqual(compute_overlay_bounds(work, 240, 66, 0), (-260, -1060))
        self.assertEqual(compute_overlay_bounds(work, 240, 66, 1), (-1900, -1060))
        self.assertEqual(compute_overlay_bounds(work, 240, 66, 2), (-260, -126))
        self.assertEqual(compute_overlay_bounds(work, 240, 66, 3), (-1900, -126))
        self.assertEqual(compute_overlay_bounds(work, 240, 66, 0, y_offset=76), (-260, -984))

        # Realize live X11 non-focus popup under Xvfb and verify non-focus + timeout auto-hide
        banner = _OverlayBanner(REAL_ICON_PATH)
        try:
            banner.show(NoticeInfo("Aim", 0, "active"), duration_ms=70)
            _pump_gtk_events()
            self.assertTrue(banner.visible)
            win = banner.window
            assert win is not None
            self.assertEqual(win.get_window_type(), Gtk.WindowType.POPUP)
            self.assertFalse(win.get_accept_focus())
            self.assertFalse(win.get_focus_on_map())
            self.assertFalse(win.get_can_focus())
            self.assertFalse(win.get_decorated())
            self.assertTrue(win.get_skip_taskbar_hint())

            deadline = time.monotonic() + 1.5
            while banner.visible and time.monotonic() < deadline:
                _pump_gtk_events()
                time.sleep(0.015)
            self.assertFalse(banner.visible, "overlay banner did not auto-hide after duration")
        finally:
            banner.close()
            _pump_gtk_events()

    def test_wayland_display_detection_and_fallback_routing(self) -> None:
        class _FakeWaylandDisplay:
            def get_name(self) -> str:
                return "wayland-0"

        class _FakeX11Display:
            def get_name(self) -> str:
                return ":99"

        self.assertTrue(is_wayland_display(_FakeWaylandDisplay()))  # type: ignore[arg-type]
        self.assertFalse(is_wayland_display(_FakeX11Display()))     # type: ignore[arg-type]

        with tempfile.TemporaryDirectory() as tmp:
            sent: list[dict[str, Any]] = []
            fb = Feedback(
                None,
                Path(tmp) / "cfg",
                REAL_ICON_PATH,
                None,
                audio_player=lambda *_: None,
                wayland_detector=lambda: True,
                dbus_notifier=lambda **kw: (sent.append(kw), 42)[1],
            )
            try:
                fb.update(1, "", "", 80)
                fb.update(1, "", "stealth", 80)
                self.assertEqual(len(sent), 1)
                self.assertEqual(sent[0]["app_name"], "PadRelay")
                self.assertEqual(sent[0]["expire_timeout"], SET_NOTICE_DURATION_MS)
                self.assertFalse(fb._presenter.set_banner.visible)
            finally:
                fb.close()

        # Exercise real GLib.Variant("(susssasa{sv}i)") packing & replaces_id unpacking
        recorded_variants: list[tuple[str, Any]] = []

        class _FakeDBusBus:
            def call_sync(
                self,
                bus_name: str,
                obj_path: str,
                iface: str,
                method: str,
                params: GLib.Variant,
                reply_type: GLib.VariantType,
                flags: Any,
                timeout_ms: int,
                cancellable: Any,
            ) -> GLib.Variant:
                self.last_target = (bus_name, obj_path, iface, method, str(reply_type.dup_string()), timeout_ms)
                recorded_variants.append((params.get_type_string(), params.unpack()))
                return GLib.Variant("(u)", (100 + len(recorded_variants),))

        wf = feedback._WaylandNotificationFallback(REAL_ICON_PATH)
        wf._bus = _FakeDBusBus()  # type: ignore[assignment]
        self.assertTrue(wf.send(NoticeInfo("Driving", 0, "active"), duration_ms=2000))
        self.assertTrue(wf.send(NoticeInfo("Base controls", 0, "restored"), duration_ms=2000))
        self.assertTrue(wf.send(battery_notice(10), duration_ms=4000))
        self.assertFalse(wf.send(NoticeInfo("Muted", NOTICE_OFF, "active"), duration_ms=2000))

        self.assertEqual(len(recorded_variants), 3)
        sig0, unpacked0 = recorded_variants[0]
        self.assertEqual(sig0, "(susssasa{sv}i)")
        self.assertEqual(unpacked0[0], "PadRelay")
        self.assertEqual(unpacked0[1], 0)
        self.assertEqual(unpacked0[3], "PadRelay  ·  Active")
        self.assertEqual(unpacked0[4], "Driving")
        self.assertEqual(unpacked0[7], 2000)
        # Second set notification coalesces in-place using replaces_id=101; battery uses separate id=0
        self.assertEqual(recorded_variants[1][1][1], 101)
        self.assertEqual(recorded_variants[2][1][1], 0)
        self.assertEqual(recorded_variants[2][1][6]["urgency"], 2)

    def test_worker_thread_update_marshals_overlay_to_gtk_main_loop(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fb = Feedback(
                None,
                Path(tmp) / "cfg",
                REAL_ICON_PATH,
                None,
                audio_player=lambda *_: None,
                wayland_detector=lambda: False,
            )
            try:
                def worker() -> None:
                    fb.update(1, "", "", 90)
                    fb.update(1, "", "sniper", 90)

                t = threading.Thread(target=worker)
                t.start()
                t.join(timeout=3.0)

                deadline = time.monotonic() + 1.5
                while not fb._presenter.set_banner.visible and time.monotonic() < deadline:
                    _pump_gtk_events()
                    time.sleep(0.01)
                self.assertTrue(fb._presenter.set_banner.visible)
                assert fb._presenter.set_banner.current_notice is not None
                self.assertEqual(fb._presenter.set_banner.current_notice.text, "Sniper")

                fb.reset()
                _pump_gtk_events()
                self.assertFalse(fb._presenter.set_banner.visible)
            finally:
                fb.close()
                _pump_gtk_events()


@unittest.skipUnless(_has_gtk_display(), "GTK3 display not available (run under xvfb-run)")
class TestGtkConfigureModalDialog(unittest.TestCase):
    def test_empty_layers_dialog_rumble_try_and_cancel_isolation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            cfg_dir = Path(tmp) / "cfg"
            parent = _MockEditorWindow(rumble_scale="80")
            rumbles: list[tuple[int, int, int, int]] = []
            fb = Feedback(
                parent,
                cfg_dir,
                REAL_ICON_PATH,
                lambda p, lo, hi, ms: rumbles.append((p, lo, hi, ms)),
                audio_player=lambda *_: None,
            )
            try:
                dlg = _FeedbackDialog(fb, "", [])
                self.assertIsNone(dlg.set_combo)
                self.assertEqual(dlg.draft_rumble_scale, 80)
                self.assertFalse(dlg.try_battery_btn.get_sensitive())

                def interact_and_cancel() -> bool:
                    # Try game vibration at 80%, then 0% (Off)
                    dlg.try_game_btn.clicked()
                    self.assertIn("80%", dlg.status_label.get_text())
                    dlg.rumble_scale_widget.set_value(0)
                    dlg.try_game_btn.clicked()
                    self.assertIn("off", dlg.status_label.get_text().lower())

                    # Select 15% battery alert and preview it
                    dlg.battery_combo.set_active_id("15")
                    self.assertTrue(dlg.try_battery_btn.get_sensitive())
                    dlg.try_battery_btn.clicked()
                    self.assertTrue(dlg.preview_presenter.battery_banner.visible)

                    # Cancel must discard all edits
                    dlg.cancel_btn.clicked()
                    return False

                GLib.idle_add(interact_and_cancel)
                accepted = dlg.run_modal()
                _pump_gtk_events()

                self.assertFalse(accepted)
                expected_power = (32767 * 80) // 100
                self.assertEqual(rumbles, [(1, expected_power, expected_power, 180)])
                self.assertEqual(parent.draft.data["general"]["rumble_scale"], "80")
                self.assertEqual(parent.changed_calls, 0)
                self.assertEqual(fb.battery_alert, 0)
                self.assertFalse((cfg_dir / "feedback.json").exists())
            finally:
                fb.close()
                parent.destroy()
                _pump_gtk_events()

    def test_full_modal_presets_balance_custom_wav_and_persistence(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cfg_dir = root / "cfg"
            valid_wav = root / "click_cue.wav"
            valid_wav.write_bytes(feedback_chime(True))
            invalid_wav = root / "corrupt.wav"
            invalid_wav.write_bytes(b"NOT_A_VALID_WAV")

            parent = _MockEditorWindow(rumble_scale="100", layer="camera", player=2)
            rumbles: list[tuple[int, int, int, int]] = []
            sounds: list[bytes] = []
            errors: list[str] = []

            fb = Feedback(
                parent,
                cfg_dir,
                REAL_ICON_PATH,
                lambda p, lo, hi, ms: rumbles.append((p, lo, hi, ms)),
                audio_player=lambda w, _ev: sounds.append(w),
            )
            try:
                chooser_queue: list[Path | None] = [valid_wav, invalid_wav]

                def fake_wav_chooser(_win: Gtk.Window) -> Path | None:
                    return chooser_queue.pop(0) if chooser_queue else None

                def fake_error_reporter(_win: Gtk.Window, msg: str) -> None:
                    errors.append(msg)

                def drive_dialog() -> bool:
                    # Find active modal dialog and verify it pre-selected parent.draft.layer == 'camera'
                    wins = [w for w in Gtk.Window.list_toplevels() if isinstance(w, Gtk.Dialog) and w.get_visible()]
                    self.assertEqual(len(wins), 1)
                    return False

                # Exercise _FeedbackDialog directly via scheduled idle callback inside real modal run()
                dlg = _FeedbackDialog(
                    fb,
                    "elden-ring",
                    ["driving", "camera"],
                    wav_chooser=fake_wav_chooser,
                    error_reporter=fake_error_reporter,
                )
                self.assertEqual(dlg.current_layer_key, "camera")

                def configure_both_sets_and_save() -> bool:
                    assert dlg.set_combo is not None
                    assert dlg.preset_combo is not None
                    assert dlg.pulse_combo is not None
                    assert dlg.length_combo is not None
                    assert dlg.balance_combo is not None
                    assert dlg.popup_combo is not None
                    assert dlg.sound_on_combo is not None
                    assert dlg.sound_off_combo is not None
                    assert dlg.try_on_btn is not None
                    assert dlg.try_off_btn is not None

                    # Switch to 'driving' set: initial state is Off, Length & Balance disabled
                    dlg.set_combo.set_active_id("driving")
                    self.assertEqual(dlg.preset_combo.get_active_id(), "0")
                    self.assertFalse(dlg.length_combo.get_sensitive())
                    self.assertFalse(dlg.balance_combo.get_sensitive())

                    # Choose 'Crisp click' preset (index 2: strength=2, balance=5, pulse_ms=60)
                    dlg.preset_combo.set_active_id("2")
                    self.assertEqual(dlg.pulse_combo.get_active_id(), "2")
                    self.assertEqual(dlg.length_combo.get_active_id(), "60")
                    self.assertEqual(dlg.balance_combo.get_active_id(), "5")
                    self.assertTrue(dlg.length_combo.get_sensitive())
                    self.assertTrue(dlg.balance_combo.get_sensitive())

                    # Change balance to 'More left' (3) -> preset auto-switches to 'custom'
                    dlg.balance_combo.set_active_id("3")
                    self.assertEqual(dlg.preset_combo.get_active_id(), "custom")

                    # Change strength to Strong (3) -> preserves motor balance (3) -> vibration=33
                    dlg.pulse_combo.set_active_id("3")
                    self.assertEqual(dlg.balance_combo.get_active_id(), "3")
                    self.assertEqual(dlg.draft_sets["driving"].vibration, 33)

                    # Match 'Heavy thump' (Strong=3, Left only=2, Standard=0) -> removes 'custom', selects '4'
                    dlg.balance_combo.set_active_id("2")
                    dlg.length_combo.set_active_id("0")
                    self.assertEqual(dlg.preset_combo.get_active_id(), "4")
                    self.assertFalse(dlg._has_custom_preset_row)

                    # Import valid custom WAV for on_sound, then attempt invalid WAV on off_sound (reverts cleanly)
                    dlg.sound_on_combo.set_active_id("choose")
                    imported_id = dlg.draft_sets["driving"].on_sound
                    self.assertTrue(valid_feedback_sound(imported_id))

                    dlg.sound_off_combo.set_active_id(BUILTIN_SOUND)
                    dlg.sound_off_combo.set_active_id("choose")
                    self.assertEqual(len(errors), 1)
                    self.assertEqual(dlg.draft_sets["driving"].off_sound, BUILTIN_SOUND)

                    dlg.popup_combo.set_active_id("2")  # Bottom right
                    dlg.try_on_btn.clicked()
                    dlg.try_off_btn.clicked()

                    # Switch to 'camera' set: verify 'driving' edits did not leak, and reuse imported WAV
                    dlg.set_combo.set_active_id("camera")
                    self.assertEqual(dlg.pulse_combo.get_active_id(), "0")
                    self.assertTrue(dlg.sound_on_combo.set_active_id(f"id:{imported_id}"))
                    dlg.popup_combo.set_active_id("4")  # Off

                    # Set game rumble scale to 55% and global battery threshold to 25%
                    dlg.rumble_scale_widget.set_value(55)
                    dlg.battery_combo.set_active_id("25")

                    drive_dialog()
                    dlg.save_btn.clicked()
                    return False

                GLib.idle_add(configure_both_sets_and_save)
                accepted = dlg.run_modal()
                _pump_gtk_events()

                self.assertTrue(accepted)
                self.assertEqual(parent.draft.data["general"]["rumble_scale"], "55")
                self.assertEqual(parent.changed_calls, 1)
                self.assertEqual(fb.battery_alert, 25)

                # Preview buttons inside modal vibrated Pad 2 with Left-only Heavy thump (55704, 0, 120ms)
                heavy_power = (65535 * 85) // 100
                self.assertEqual(rumbles, [(2, heavy_power, 0, 120), (2, heavy_power, 0, 120)])

                # Reload into a brand-new Feedback instance to verify atomic disk persistence
                fb2 = Feedback(None, cfg_dir, REAL_ICON_PATH, None, audio_player=lambda *_: None)
                try:
                    self.assertEqual(fb2.battery_alert, 25)
                    drv = fb2.layer_config("elden-ring", "driving")
                    cam = fb2.layer_config("elden-ring", "camera")
                    self.assertEqual(drv.notice, 2)
                    self.assertEqual(drv.vibration, 23)
                    self.assertEqual(drv.pulse_ms, 0)
                    self.assertEqual(drv.off_sound, BUILTIN_SOUND)
                    self.assertTrue(valid_feedback_sound(drv.on_sound))
                    self.assertEqual(cam.notice, NOTICE_OFF)
                    self.assertEqual(cam.on_sound, drv.on_sound)
                finally:
                    fb2.close()
            finally:
                fb.close()
                parent.destroy()
                _pump_gtk_events()

    def test_public_configure_entrypoint_end_to_end(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            cfg_dir = Path(tmp) / "cfg"
            parent = _MockEditorWindow(rumble_scale="90")
            fb = Feedback(
                parent,
                cfg_dir,
                REAL_ICON_PATH,
                lambda *_: True,
                audio_player=lambda *_: None,
            )
            try:
                def accept_public_modal() -> bool:
                    dialogs = [
                        w
                        for w in Gtk.Window.list_toplevels()
                        if isinstance(w, Gtk.Dialog) and w.get_visible()
                    ]
                    self.assertEqual(len(dialogs), 1)
                    dlg_win = dialogs[0]
                    self.assertTrue(dlg_win.get_modal())
                    self.assertIs(dlg_win.get_transient_for(), parent)

                    # Locate the Gtk.Scale inside the modal and set rumble_scale to 35%
                    def adjust_widgets(container: Gtk.Container) -> None:
                        for child in container.get_children():
                            if isinstance(child, Gtk.Scale):
                                child.set_value(35)
                            elif isinstance(child, Gtk.Container):
                                adjust_widgets(child)

                    adjust_widgets(dlg_win)
                    dlg_win.response(Gtk.ResponseType.OK)
                    return False

                GLib.idle_add(accept_public_modal)
                result = fb.configure("hades", ["dash"])
                _pump_gtk_events()

                self.assertTrue(result)
                self.assertEqual(parent.draft.data["general"]["rumble_scale"], "35")
                self.assertEqual(parent.changed_calls, 1)

                # Verify real profile_model.Draft undo/dump compatibility when rumble_scale changes
                import profile_model

                sample_conf = "[general]\nname = default\nrumble_scale = 100\n[buttons]\na = a\n"
                real_draft = profile_model.Draft(sample_conf, sample_conf)
                parent.draft = real_draft  # type: ignore[assignment]
                parent.changed = real_draft.record  # type: ignore[method-assign]

                def set_real_draft_rumble() -> bool:
                    dialogs = [
                        w
                        for w in Gtk.Window.list_toplevels()
                        if isinstance(w, Gtk.Dialog) and w.get_visible()
                    ]
                    dlg_win = dialogs[0]

                    def adjust_widgets(container: Gtk.Container) -> None:
                        for child in container.get_children():
                            if isinstance(child, Gtk.Scale):
                                child.set_value(62)
                            elif isinstance(child, Gtk.Container):
                                adjust_widgets(child)

                    adjust_widgets(dlg_win)
                    dlg_win.response(Gtk.ResponseType.OK)
                    return False

                GLib.idle_add(set_real_draft_rumble)
                self.assertTrue(fb.configure("hades", []))
                self.assertTrue(real_draft.dirty)
                self.assertIn("rumble_scale = 62", profile_model.dump(real_draft.data))
                real_draft.undo(-1)
                self.assertEqual(real_draft.data["general"]["rumble_scale"], "100")
                self.assertFalse(real_draft.dirty)
            finally:
                fb.close()
                parent.destroy()
                _pump_gtk_events()


if __name__ == "__main__":
    unittest.main()

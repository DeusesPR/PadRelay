"""Verify imports, playback and Find in the real editor on a private desktop."""

import argparse
import hashlib
import json
import math
import struct
import tempfile
import time
import wave
from pathlib import Path

from app_switch import build
from editor_ui import RAISED, Editor, require
from locator import Session, settings
from windows_session import until


def prepare(crate):
    # Only replace the external picker and speakers inside the disposable
    # copy. No native file dialog or sound can escape the test desktop.
    file = crate / "src/editor/sounds.rs"
    source = file.read_text(encoding="utf8")
    old = """super::focus::pick_file(
            w,
            rfd::FileDialog::new()
                .set_title("Choose a recording to trim")
                .add_filter("Audio files", EXTENSIONS),
        )"""
    require(source.count(old) == 1, "Check audio picker override")
    file.write_text(
        source.replace(
            old,
            """std::env::var_os("PADRELAY_QA_DIR")
            .map(|dir| PathBuf::from(dir).join("Whistle.wav"))
            .filter(|p| p.is_file() && EXTENSIONS.contains(&"wav"))""",
        ),
        encoding="utf8",
    )

    file = crate / "src/editor/alerts.rs"
    source = file.read_text(encoding="utf8")
    start = source.index("            #[cfg(windows)]\n            let sink")
    end = source.index(
        "            self.player = Some(Player::with_output(sink));", start
    )
    file.write_text(
        source[:start]
        + """            struct Speaker(std::path::PathBuf);
            impl feedback::AudioDevice for Speaker {
                fn play(&self, pcm: &[u8]) -> bool {
                    std::fs::write(&self.0, pcm.len().to_string()).is_ok()
                }
                fn idle(&self) {
                    let _ = std::fs::write(&self.0, "stop");
                }
            }
            let scratch = std::path::PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap());
            let sink = std::sync::Arc::new(Speaker(scratch.join("speaker")));
"""
        + source[end:],
        encoding="utf8",
    )


def recording(path):
    with wave.open(str(path), "wb") as wav:
        wav.setparams((1, 2, 8000, 0, "NONE", ""))
        for k in range(83):
            # A changing envelope makes the start and end times visible.
            wav.writeframes(
                b"".join(
                    struct.pack("<h", round((5000 + k % 9 * 1600) * math.sin(i / 5)))
                    for i in range(4000)
                )
            )
    return hashlib.sha256(path.read_bytes()).digest()


def run(exe, home, options, from_finder):
    home.mkdir()
    config = settings(home, False)
    source = home / "Whistle.wav"
    digest = recording(source)
    sounds = config / "padrelay-next-sounds.json"
    find = config / "padrelay-next-locator.json"
    clips = config / "controller-sounds"
    trace = home / "events.hid"
    speaker = home / "speaker"
    app = Session(exe, home, options.scale)
    editor = Editor(app, options)

    def capture(name):
        editor.park()
        time.sleep(0.35)
        return editor.frame(name)

    def step(index):
        (home / "cursor").write_text(str(index) + "\n", encoding="ascii")
        time.sleep(0.2)

    def read(path):
        return path.read_text(encoding="ascii") if path.exists() else ""

    def packets():
        return read(trace).splitlines()

    def last(prefix):
        until(prefix, lambda: packets() and packets()[-1].startswith("11 " + prefix))

    def audio(name, text):
        until(name, lambda: read(speaker) == text)

    try:
        handoff = () if from_finder else ("--review-sound", str(source))
        app.start(handoff=handoff)
        editor.size(1360, 810)
        time.sleep(1.6)
        if from_finder:
            editor.open("tools")
            editor.click(365, 275)  # Find controller
            finder = capture("find-import")
            editor.click(1179, 331)
            trim = capture("find-trim")
            require(trim != finder, "Find did not open the trimmer")
            editor.click(1092, 508)
            require(capture("find-canceled") == finder, "Cancel did not return to Find")
            require(not sounds.exists() and not find.exists(), "Cancel saved settings")
            editor.click(1179, 331)
        capture("trim")
        require(not packets() and not speaker.exists(), "Opening a file played it")
        require(
            not sounds.exists() and not find.exists(), "Opening a file saved settings"
        )
        editor.click(284, 296)
        editor.click(724, 424)  # Length
        capture("selection")
        editor.size(800, 400)
        # The editor can be ready before the controller helper finishes
        # loading SDL. A disabled preview button intentionally ignores clicks.
        def pad_ready():
            return RAISED in editor.region(editor.frame(), 90, 309, 80, 4)

        editor.park()
        until("Pad 1 preview to become enabled", pad_ready, timeout=30)
        capture("trim-compact")
        editor.click(129, 324)
        last("881f")
        require(
            len(list(clips.glob("preview-*.wav"))) == 1, "Expected one temporary clip"
        )
        editor.click(129, 324)
        last("86010200")
        until("preview cleanup", lambda: not list(clips.glob("*.wav")))
        require(
            not sounds.exists() and not find.exists(), "Preview changed a preference"
        )
        editor.size(1360, 810)
        capture("trim-stopped")
        editor.click(1199, 508)  # Save clip
        until("saved clip", sounds.exists)
        cfg = json.loads(read(sounds))
        require(all(not s["enabled"] for s in cfg["events"]), "An event was enabled")
        (item,) = cfg["library"]
        require(14500 <= item["duration_ms"] <= 16500, "Wrong trim length")
        require(item["name"] == "Whistle", "Clip name lost")
        selected = clips / (item["id"] + ".wav")
        data = selected.read_bytes()
        require(hashlib.sha256(data).hexdigest() == item["id"], "Invalid stored clip")
        require(str(home) not in read(sounds), "Local path exposed")

        if from_finder:
            require(
                cfg["events"][0]["sound"] == "glass-on", "Find changed connect audio"
            )
            until("saved locator", find.exists)
        else:
            require(cfg["events"][0]["sound"] == item["id"], "Missing clip assignment")
            require(not find.exists(), "Saving the trim also changed Find")
            capture("clip-saved")
            editor.click(1187, 458)
            until("Use for Find", find.exists)
            editor.open("tools")
            editor.click(365, 275)  # Find controller
        capture("finder")
        choice = json.loads(read(find))
        require(
            choice["tone"] == "Custom" and choice["custom"] == item["id"],
            "Wrong Find clip",
        )
        editor.click(1199, 359)  # Listen on PC
        audio("PC preview", str(len(data)))
        editor.click(1199, 359)  # Listen on PC
        audio("PC stopped", "stop")
        editor.click(1046, 557)  # Find Pad 1
        until("new stream", lambda: packets().count("11 86020208") == 2)
        step(1)
        last("881f")
        step(2)
        last("86010200")
        capture("found")
        require(
            packets().count("11 86010200") == 2, "Expected a clean stop for each stream"
        )
        require(
            all(p.startswith("11 ") for p in packets()), "Played on another controller"
        )
        require(
            hashlib.sha256(source.read_bytes()).digest() == digest,
            "Modified the original",
        )
        require(not editor.file.exists(), "Sound changes wrote game profiles")
        require(not list(clips.glob("preview-*")), "Leaked a preview")
    finally:
        app.finish()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scale", type=float, default=1)
    parser.add_argument("--output", type=Path)
    opts = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="padrelay-sounds-") as directory:
        root = Path(directory)
        exe = build(root, prepare)
        for label in ("sounds", "find"):
            options = argparse.Namespace(
                scale=opts.scale, output=opts.output / label if opts.output else None
            )
            run(exe, root / label, options, label == "find")
    print("Sound import, trim, preview, Find and Steam acknowledgement passed.")


if __name__ == "__main__":
    main()

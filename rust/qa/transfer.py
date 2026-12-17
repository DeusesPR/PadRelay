"""Exchange real layouts between the two staged apps using only offline commands."""

import json
import subprocess
import sys
import tempfile
from collections.abc import Callable
from pathlib import Path

from console import terminal

ROOT = Path(__file__).resolve().parents[2]
V1, V2 = "Travel layout.json", "Adjusted travel.json"

# Exercise the actual time boundaries on both sides of the transfer.
BASE = """
press guide
expect_action open-editor 1
release guide
expect_action open-editor 0
press l4
expect_btn x 1
expect_axis rapid 10 10
advance 50
expect_btn x 0
advance 50
expect_btn x 1
release l4
expect_btn x 0
press r4
expect_action key-65 1
expect_action mouse-right 1
release r4
expect_action key-65 0
expect_action mouse-right 0
press l5
press r5
advance 239
expect_set base controls
advance 1
expect_set Alternate
press a
expect_action y 1
expect_action a 0
release a
release r5
release l5
expect_set base controls
press a
expect_action a 1
release a
expect_action a 0
axis rt 12000
expect_btn b 1
axis rt 31000
expect_btn b 0
axis rt 12000
expect_btn b 0
axis rt 0
axis lx 16000
axis ly 3000
"""
# This shallow diagonal is inside the axial Y deadzone but outside a
# radial deadzone. A lost response setting would turn it into a straight line.
AXIAL = BASE + "expect_axis ly 0 0\n"
RADIAL = (
    BASE
    + """
expect_axis ly 1 32767
press rpad-click
advance 499
expect_action key-32 0
advance 1
expect_action key-32 1
release rpad-click
expect_action key-32 0
gyro 0 -3.5 0
expect_axis rx 0 0
pad right down 0.5 0.5
expect_axis rx 0 0
press r4
expect_axis rx 32767 32767
release r4
expect_axis rx 0 0
pad right up
gyro 0 0 0
"""
)


def export(run: Callable[..., str], directory: Path, name: str) -> bytes:
    run("export", name)
    data = (directory / name).read_bytes()
    layout = json.loads(data)
    expected = "padrelay-layout-1" if name == V1 else "padrelay-layout-2"
    if layout["format"] != expected:
        raise RuntimeError(f"Expected {expected} for {name}.")
    if set(layout) != {"format", "Title", "Profile"} or set(layout["Profile"]) & {
        "executable",
        "aliases",
        "calibration",
        "title",
    }:
        raise RuntimeError("Unexpected private fields in layout.")
    return data


def receive(run: Callable[..., str], directory: Path, name: str, data: bytes) -> None:
    # Keep the leaf name. Renaming an export intentionally changes its title.
    source = directory / "From other desktop" / name
    source.parent.mkdir()
    source.write_bytes(data)
    run("validate", str(source))
    run("import", str(source), "--apply")
    if export(run, directory, name) != data or source.read_bytes() != data:
        raise RuntimeError(f"Layout changed during transfer of {name}.")


def windows(directory: Path) -> None:
    run = terminal(ROOT / "dist/rust-next/PadRelay-Next-CLI.exe", directory)
    run("map", "steam", "open-editor")
    run("map", "l4", "x", "--mode", "rapid", "--rate", "10")
    run("map", "r4", "key-65", "--also", "mouse-right")
    run("switch", "Alternate", "l5", "--second", "r5", "--hold-ms", "240")
    run("map", "a", "y", "--set", "Alternate")
    run("axis", "left-stick", "--deadzone", "12", "--curve", "precision")
    run("axis", "right-trigger", "--soft", "16", "--threshold", "74")
    run("map", "rt-soft", "b")
    run("rumble", "75")
    run("simulate", "--script", "-", script=AXIAL)
    # Only portable bytes cross the pipe. Each desktop has its own empty
    # settings directory on its native file system.
    reply = subprocess.run(
        ["wsl.exe", "--exec", "python3", "-B", "rust/qa/transfer.py", "--linux"],
        cwd=ROOT,
        input=export(run, directory, V1),
        stdout=subprocess.PIPE,
        timeout=120,
        check=True,
    ).stdout
    receive(run, directory, V2, reply)
    run("simulate", "--script", "-", script=RADIAL)
    print("Windows and Linux preserved both layout formats and all simulated actions.")


def linux(directory: Path) -> None:
    run = terminal(ROOT / "dist/rust-next-linux/padrelay-next", directory)
    receive(run, directory, V1, sys.stdin.buffer.read(8192))
    run("simulate", "--script", "-", script=AXIAL)
    run("map", "rpad-click", "key-32", "--mode", "long", "--delay", "500")
    run("axis", "left-stick", "--response", "radial", "--sensitivity", "108")
    run("axis", "gyro", "--target", "right-stick", "--activation", "rpad-touch+key-65+mouse-right")
    run("simulate", "--script", "-", script=RADIAL)
    sys.stdout.buffer.write(export(run, directory, V2))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="PadRelay exchange ") as scratch:
        if sys.platform == "win32" and len(sys.argv) == 1:
            windows(Path(scratch))
        elif sys.platform == "linux" and sys.argv[1:] == ["--linux"]:
            linux(Path(scratch))
        else:
            sys.exit(
                "Start this check from Windows with both previews built and WSL ready."
            )

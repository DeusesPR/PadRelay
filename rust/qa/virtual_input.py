"""Measure the Rust reader and mapper with SDL's in-process virtual driver only."""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SDL = ROOT / "deps/SDL"
RUST = ROOT / "rust"
WINDOWS = os.name == "nt"
PATCHES = [
    ROOT / "installer/patches" / f"triton-{p}.patch" for p in ["guide", "reconnect"]
] + [RUST / "patches/steam-slot.patch"]


def build(jobs, *, game_hid=False):
    pin = (
        subprocess.check_output(["git", "rev-parse", "HEAD:deps/SDL"], cwd=ROOT)
        .decode()
        .strip()
    )
    key = hashlib.sha256(pin.encode() + Path(__file__).read_bytes())
    patches = list(PATCHES)
    if game_hid:
        if not WINDOWS:
            raise RuntimeError("The simulated Windows HID provider needs Windows")
        provider = RUST / "qa/game-hid-windows.c"
        key.update(provider.read_bytes())
        patches.append(RUST / "patches/triton-access.patch")
    for patch in patches:
        key.update(patch.read_bytes())
    target = RUST / os.environ.get("CARGO_TARGET_DIR", "target")
    cache = target.resolve() / "qa-virtual" / key.hexdigest()[:16]
    output = cache / ("SDL3.dll" if WINDOWS else "libSDL3.so.0")
    if output.is_file():
        return output
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="pr-input-") as tmp:
        source = Path(tmp) / "src"
        source.mkdir()
        archive = Path(tmp) / "sdl.tar"
        subprocess.run(
            [
                "git",
                "-c",
                "core.autocrlf=false",
                "archive",
                "-o",
                archive,
                pin,
                "CMakeLists.txt",
                "cmake",
                "src",
                "include",
                "LICENSE.txt",
                "build-scripts",
            ],
            cwd=SDL,
            check=True,
        )
        subprocess.run(["cmake", "-E", "tar", "xf", archive], cwd=source, check=True)
        subprocess.run(
            ["git", "-c", "core.autocrlf=false", "apply", "--no-index", *patches],
            cwd=source,
            env=dict(os.environ, GIT_CEILING_DIRECTORIES=tmp),
            check=True,
        )
        # Never enumerate host controllers. For the Windows game client keep
        # the stock HIDAPI joystick driver but substitute its OS boundary.
        drivers = "&SDL_VIRTUAL_JoystickDriver"
        if game_hid:
            shutil.copyfile(provider, source / "src/hidapi/windows/hid.c")
            drivers = "&SDL_HIDAPI_JoystickDriver, " + drivers
        joystick = source / "src/joystick/SDL_joystick.c"
        code = joystick.read_text(encoding="utf-8")
        marker = "static SDL_JoystickDriver *SDL_joystick_drivers[] = {"
        start = code.index(marker) + len(marker)
        end = code.index("\n};", start)
        if "&SDL_VIRTUAL_JoystickDriver" not in code[start:end]:
            raise RuntimeError("Unexpected SDL joystick driver table")
        joystick.write_text(
            code[:start] + "\n    " + drivers + code[end:],
            encoding="utf-8",
            newline="\n",
        )
        revision = "PadRelay-Simulated-HID" if game_hid else "PadRelay-Virtual-Only"
        cmake = [
            "cmake",
            "-S",
            source,
            "-B",
            "build",
            "-G",
            "Ninja",
            "-DCMAKE_BUILD_TYPE=Release",
            "-DSDL_REVISION=" + revision,
            "-DSDL_SHARED=ON",
            "-DSDL_STATIC=OFF",
            "-DSDL_INSTALL=OFF",
            "-DSDL_VIRTUAL_JOYSTICK=ON",
            "-DSDL_TEST_LIBRARY=OFF",
            "-DSDL_CAMERA=OFF",
            "-DSDL_AUDIO=OFF",
            "-DSDL_GPU=OFF",
            "-DSDL_HIDAPI=ON",
            "-DSDL_HIDAPI_JOYSTICK=" + ("ON" if game_hid else "OFF"),
        ]
        if WINDOWS:
            cmake += ["-DCMAKE_SHARED_LINKER_FLAGS=-static -s"]
        else:
            cmake += [
                "-DSDL_UNIX_CONSOLE_BUILD=ON",
                "-DSDL_X11=OFF",
                "-DSDL_WAYLAND=OFF",
            ]
        subprocess.run(cmake, cwd=tmp, check=True, stdout=sys.stderr)
        subprocess.run(
            [
                "cmake",
                "--build",
                "build",
                "--target",
                "SDL3-shared",
                "--parallel",
                str(jobs),
            ],
            cwd=tmp,
            check=True,
            stdout=sys.stderr,
        )
        built = Path(tmp) / "build" / output.name
        if revision.encode() not in built.read_bytes():
            raise RuntimeError("Isolated driver marker missing")
        shutil.copyfile(built, output)
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--build-only", action="store_true")
    args = parser.parse_args()
    library = build(args.jobs)
    if not args.build_only:
        subprocess.run(
            [
                "cargo",
                "test",
                "--release",
                "--locked",
                "--offline",
                "--no-default-features",
                "--lib",
                "input::virtual_pad::reader_cost",
                "--",
                "--ignored",
                "--nocapture",
            ],
            cwd=RUST,
            check=True,
            env=dict(os.environ, PADRELAY_VIRTUAL_SDL=str(library)),
        )

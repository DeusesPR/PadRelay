"""Two ordinary processes with real Win32 sharing and simulated Triton HID.
No system paths, global SDL hints, physical controllers or driver operations.
"""
import hashlib
import json
import os
import queue
import shutil
import struct
import subprocess
import threading
import time
from contextlib import ExitStack


def check(executable, directory, reader, xbox):
    home = directory / "automatic access"
    home.mkdir()
    exe = home / executable.name
    shutil.copyfile(executable, exe)
    shutil.copyfile(reader.with_name("SDL3.dll"), home / "SDL3.dll")
    paths = [home / f"130{i}.pad" for i in range(2, 6)]
    for path in paths:
        path.touch()
    pressed = home / "pressed"
    env = {k: v for k, v in os.environ.items() if not k.startswith(("SDL_", "Steam"))}
    env.update(
        APPDATA=str(home), LOCALAPPDATA=str(home), USERPROFILE=str(home),
        PADRELAY_QA_DIR=str(home), PADRELAY_QA_HID=str(home),
    )
    subprocess.run(
        [exe, "map", "a", "b"], cwd=home, env=env, check=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=10,
    )
    config = home / "PadRelay-Next"
    revision = hashlib.sha256((config / "preferences.json").read_bytes()).digest()
    play = {"Play": [[0] * 4, list(revision)]}

    def game(raw, buttons):
        # Deliberately start the game directly. No wrapper or environment
        # filtering. The extra player must remain usable in every mode.
        lines = subprocess.check_output(
            [reader, str(buttons)], cwd=home, env=env, text=True, timeout=10,
        ).splitlines()
        expected = ["045e:028e A=0 B=1", "1234:abcd A=0 B=0"]
        expected.extend(f"28de:{pid} A=1 B=0" for pid in raw)
        assert sorted(lines) == sorted(expected * 2), (lines, expected)

    def can_read(path):
        try:
            with path.open("rb"):
                return True
        except PermissionError:
            return False

    all_raw = [p.stem for p in paths]
    pressed.touch()
    subprocess.run([reader, "--sound-ports"], cwd=home, env=env, check=True, timeout=10)
    pressed.unlink()
    assert all(can_read(p) for p in paths)
    with ExitStack() as stack:
        relay = stack.enter_context(subprocess.Popen(
            [exe, "--relay"], cwd=home, env=env, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, text=True, encoding="utf-8",
        ))
        stack.callback(relay.kill)
        notices = queue.Queue()

        def receive():
            for line in relay.stdout:
                notices.put(json.loads(line))
            notices.put(None)

        threading.Thread(target=receive, daemon=True).start()

        def send(message):
            relay.stdin.write(json.dumps(message) + "\n")
            relay.stdin.flush()

        def wait(test):
            deadline = time.monotonic() + 12
            last = None
            while True:
                try:
                    item = notices.get(timeout=max(0, deadline - time.monotonic()))
                except queue.Empty as e:
                    raise AssertionError(f"Missing relay event, last={last!r}") from e
                if item is None or "Error" in item or "Warning" in item:
                    raise AssertionError(item)
                if test(item):
                    return item
                if "Input" not in item:
                    last = item

        wait(lambda m: "Input" in m and all(m["Input"][0]["ids"]))
        # Keep the first controller busy across Play. The rest should still
        # be protected, with no attempt to close another app's file.
        with paths[0].open("rb") as busy:
            send(play)
            wait(lambda m: m == "Started")
            pads = [xbox(stack, home, i) for i in range(1, 5)]
            wait(lambda m: "Protection" in m and
                 sorted(m["Protection"]) == ["Active"] * 3 + ["Busy"])
            assert can_read(paths[0]) and not busy.closed
            assert all(not can_read(p) for p in paths[1:])
            pressed.touch()
            for pad in pads:
                pad.expect(0x2000)
            game(["1302"], 0x2000)
            pressed.unlink()
            for pad in pads:
                pad.expect()
            send("Pause")
            wait(lambda m: "Editing" in m)
            assert all(can_read(p) for p in paths)
        print("Busy reader preserved, three other pads protected, pause released all four.")
        send(play)
        wait(lambda m: m == {"Protection": ["Active"] * 4})
        pressed.touch()
        reports = [p.expect(0x2000) for p in pads]
        assert all(not can_read(p) for p in paths)
        buttons = struct.unpack_from("<H", reports[0], 2)[0]
        game([], buttons)
        pressed.unlink()
        for pad in pads:
            pad.expect()
        send("Pause")
        wait(lambda m: "Editing" in m)
        print("Four protected controllers, direct game launch, mapped B only and release passed.")
        # Check preference roundtrip without having to close the editor or
        # reload the actual profile, then restore the default.
        display = config / "padrelay-next-display.json"
        display.write_text('{"protect_input":false}', encoding="utf8")
        send(play)
        wait(lambda m: m == "Started")
        pressed.touch()
        for pad in pads:
            pad.expect(0x2000)
        game(all_raw, buttons)
        pressed.unlink()
        send("Pause")
        wait(lambda m: "Editing" in m)
        display.unlink()
        send(play)
        wait(lambda m: m == {"Protection": ["Active"] * 4})
        assert all(not can_read(p) for p in paths)
        relay.kill()
        relay.wait(timeout=5)
        assert all(can_read(p) for p in paths)
        pressed.touch()
        game(all_raw, buttons)
        print("Opt-out and forced-exit cleanup restored all four physical readers.")

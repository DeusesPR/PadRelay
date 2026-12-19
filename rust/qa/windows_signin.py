"""Multi-process Windows QA for opt-in sign-in service and lock/unlock handoff.

Stages a temporary copy of PadRelay with isolated Local\\ sync objects,
fake_sdl.rs, and mock USB/IP + desktop capture (never touches real host
services, drivers, or user data).
"""

import hashlib
import json
import os
import queue
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time
from contextlib import ExitStack
from pathlib import Path

import windows_session as ws

ROOT = Path(__file__).resolve().parents[1]


class SignInHid:
    """Client of the Composite HID keyboard + 16-bit relative mouse USB/IP endpoint (bus 2-1)."""

    def __init__(self, stack, home, attempt=0):
        bus = b"2-1"

        def attached():
            ports = [p for p, name in ws.rows(home / "attached") if name == bus]
            return int(ports[attempt]) if len(ports) > attempt else None

        self.port = ws.until("sign-in HID (2-1) to attach", attached)
        self.conn = stack.enter_context(
            socket.create_connection(("127.0.0.1", self.port), timeout=4)
        )
        self.seq = 0
        self.conn.sendall(struct.pack(">HHI32s", 0x111, 0x8003, 0, bus))
        reply = self.read(320)
        assert struct.unpack_from(">HHI", reply) == (0x111, 3, 0)
        assert struct.unpack_from(">HH", reply, 308) == (0x1209, 0x5052)
        assert reply[319] == 2  # bNumInterfaces == 2
        assert reply[264:296].rstrip(b"\0") == bus

        # Verify HID Report Descriptors for both keyboard (63 bytes) and mouse (52 bytes).
        assert len(self.control_in(bytes([0x81, 0x06, 0x00, 0x22, 0, 0, 64, 0]), 64)) == 63
        assert len(self.control_in(bytes([0x81, 0x06, 0x00, 0x22, 1, 0, 64, 0]), 64)) == 52

    def read(self, length):
        result = b""
        while len(result) < length:
            part = self.conn.recv(length - len(result))
            if not part:
                raise EOFError("Sign-in HID connection closed early")
            result += part
        return result

    def control_in(self, setup, xfer_len):
        return self._in_transfer(0, setup, xfer_len)

    def read_ep1(self):
        return self._in_transfer(1, b"\0" * 8, 8)

    def read_ep2(self):
        data = self._in_transfer(2, b"\0" * 8, 8)
        assert len(data) == 5, f"unexpected mouse report len {len(data)}"
        return struct.unpack("<Bhh", data)

    def _in_transfer(self, ep, setup, xfer_len):
        self.seq += 1
        req = struct.pack(">7I12x8s", 1, self.seq, 0, 1, ep, 0, xfer_len, setup)
        self.conn.sendall(req)
        hdr = self.read(48)
        cmd, seq, _, _, _, status, length = struct.unpack_from(">7I", hdr)
        assert cmd == 3 and seq == self.seq and status == 0, hdr
        return self.read(length) if length else b""


def build_qa_cli(directory: Path) -> Path:
    prefix = f"Local\\PadRelay.Next.SignIn.QA.{os.getpid()}"

    def prepare(stage: Path) -> None:
        def replace(path: str, old: str, new: str) -> None:
            p = stage / "src" / path
            text = p.read_text(encoding="utf8")
            if text.count(old) != 1:
                raise RuntimeError(f"Expected unique hook in {path}")
            p.write_text(text.replace(old, new), encoding="utf8")

        replace(
            "signin/sync.rs",
            'r"Global\\PadRelay.Next.SignIn"',
            f'r"{prefix}"',
        )
        replace(
            "signin/runtime.rs",
            "pub(crate) fn run_service_loop(",
            "pub fn run_service_loop(",
        )
        replace(
            "signin/runtime.rs",
            "pub(crate) fn serve_scm()",
            """pub fn run_qa_loop() -> i32 {
    let dir = PathBuf::from(std::env::var_os("PADRELAY_QA_SIGNIN_DIR").expect("missing QA signin dir"));
    let state_path = dir.join("console_state");
    let stop_path = dir.join("stop_service");
    let sync = sync::ServiceSync::create(sync::prefix(), false).expect("create QA sync");
    let stop_event = create_anon_event(true).expect("stop event");
    let session_event = create_anon_event(false).expect("session event");
    let ready_path = dir.join("service_ready");
    fs::write(&ready_path, b"ready").expect("mark ready");

    let stop_raw = stop_event.as_raw_handle() as usize;
    let session_raw = session_event.as_raw_handle() as usize;
    let state_watch = state_path.clone();
    std::thread::spawn(move || {
        let mut last = fs::read_to_string(&state_watch).unwrap_or_default();
        loop {
            if stop_path.exists() {
                unsafe {
                    SetEvent(stop_raw as RawHandle);
                }
                break;
            }
            let cur = fs::read_to_string(&state_watch).unwrap_or_default();
            if cur != last {
                last = cur;
                unsafe {
                    SetEvent(session_raw as RawHandle);
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    });

    let sdl = std::env::current_exe().unwrap().with_file_name("SDL3.dll");
    let read_console = || match fs::read_to_string(&state_path).as_deref().map(str::trim) {
        Ok("signin") => ConsoleState::SignInOrLocked,
        _ => ConsoleState::Unlocked,
    };
    let _ = run_service_loop(&sync, &stop_event, &session_event, read_console, &sdl);
    0
}

pub(crate) fn serve_scm()""",
        )
        replace(
            "signin.rs",
            "pub fn serve() -> i32 {",
            """#[cfg(windows)]
pub fn run_qa() -> i32 {
    runtime::run_qa_loop()
}

pub fn serve() -> i32 {""",
        )
        replace(
            "terminal.rs",
            '    if std::env::args_os().nth(1).is_some_and(|s| s == "--relay") {',
            """    if std::env::args_os().nth(1).is_some_and(|s| s == "--qa-signin-loop") {
        std::process::exit(padrelay::signin::run_qa());
    }
    if std::env::args_os().nth(1).is_some_and(|s| s == "--relay") {""",
        )
        for src, dest in (
            ("driver.rs", "windows_xbox/driver.rs"),
            ("sender.rs", "desktop/windows/sender.rs"),
        ):
            shutil.copyfile(ROOT / "qa/mock_windows" / src, stage / "src" / dest)

    stage = ws.stage_sources(directory, prepare)
    cache = ROOT / "target" / "qa-windows"
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--offline",
            "--bin",
            "padrelay-cli",
            "--no-default-features",
            "--target-dir",
            cache,
        ],
        cwd=stage,
        check=True,
    )
    exe = directory / "PadRelay-Next-CLI.exe"
    shutil.copyfile(cache / "debug/padrelay-cli.exe", exe)
    subprocess.run(
        [
            "rustc",
            "--edition",
            "2024",
            "--crate-name",
            "sdl3",
            "--crate-type",
            "cdylib",
            "-C",
            "panic=abort",
            "-o",
            directory / "SDL3.dll",
            ROOT / "tests/fixtures/fake_sdl.rs",
        ],
        check=True,
        cwd=directory,
    )
    return exe


def write_script(path: Path, stages: list[list[str]]) -> None:
    lines = []
    for i, events in enumerate(stages):
        clock = 1_000_000_000 + i * 100_000_000
        lines.append(f"poll {clock}")
        for j, event in enumerate(events):
            if event.startswith(("button", "axis", "touch")):
                lines.append(f"{event} {clock - len(events) + j + 1}")
            else:
                lines.append(event)
        lines.append("end")
    path.write_text("\n".join(lines) + "\n", encoding="ascii")


def write_state(path: Path, value: str) -> None:
    tmp = path.with_suffix(".tmp")
    tmp.write_text(value, encoding="ascii")
    tmp.replace(path)


def expect_xbox_state(pad, buttons=0, lt=0, rt=0, lx=0, ly=0):
    deadline = time.monotonic() + 4
    while True:
        report = pad.transfer()
        assert len(report) == 20 and report[:2] == b"\x00\x14"
        fields = struct.unpack_from("<HBBhhhh", report, 2)
        if fields == (buttons, lt, rt, lx, ly, 0, 0):
            return report
        if time.monotonic() > deadline:
            raise AssertionError(
                f"Expected ({buttons:#x}, lt={lt}, rt={rt}, lx={lx}, ly={ly}). Last report {fields}"
            )


def verify() -> None:
    with tempfile.TemporaryDirectory(prefix="padrelay-signin-qa-") as tmp:
        root = Path(tmp)
        exe = build_qa_cli(root)

        svc_dir = root / "svc_qa"
        user_dir = root / "user_qa"
        svc_dir.mkdir()
        user_dir.mkdir()

        write_state(svc_dir / "console_state", "signin")
        write_script(
            svc_dir / "script",
            [
                ["add 11 0x28de 0x1302"],
                ["button 11 0 1"],  # step 1: stock Xbox A down
                ["button 11 0 0"],  # step 2: stock Xbox A up
                ["button 11 11 1"],  # step 3: D-pad Up -> Left Stick up (no Xbox D-pad bit)
                ["button 11 11 0", "button 11 14 1"],  # step 4: D-pad Right -> Left Stick right
                ["button 11 14 0", "button 11 5 1"],  # step 5: Steam/Guide suppressed at sign-in
                ["button 11 5 0"],  # step 6: Steam/Guide up
                ["axis 11 5 24000"],  # step 7: R2 -> HID left click (no Xbox RT)
                ["axis 11 5 0"],  # step 8: R2 release -> HID mouse up
                [  # step 9: Right Trackpad swipe right + Right Trackpad Click (button 21)
                    "touch 11 1 0 1 0.2 0.5",
                    "touch 11 1 0 1 0.5 0.5",
                    "touch 11 1 0 1 0.8 0.5",
                    "button 11 21 1",
                    "button 11 21 0",
                    "touch 11 1 0 0 0.8 0.5",
                ],
                ["button 11 15 1", "button 11 15 0"],  # step 10: Quick (...) -> Win+Ctrl+O
                ["button 11 20 1", "button 11 20 0"],  # step 11: Left Trackpad Click (20) -> PIN mode
                [  # step 12: Direct PIN digits & edit keys
                    "button 11 11 1", "button 11 11 0",  # D-pad Up -> '1'
                    "button 11 3 1",  "button 11 3 0",   # Y -> '5'
                    "button 11 9 1",  "button 11 9 0",   # LB -> '9'
                    "button 11 10 1", "button 11 10 0",  # RB -> '0'
                    "button 11 17 1", "button 11 17 0",  # L4 -> Backspace
                    "button 11 6 1",  "button 11 6 0",   # Start -> Enter
                ],
                ["button 11 4 1", "button 11 4 0"],   # step 13: Back -> exit PIN mode cleanly
                ["button 11 0 1", "button 11 0 0"],   # step 14: fresh Xbox A tap after exit
            ],
        )
        (svc_dir / "cursor").write_text("0", encoding="ascii")

        write_script(
            user_dir / "script",
            [
                ["add 21 0x28de 0x1302"],
                ["button 21 0 1", "button 21 0 0"],  # step 1: unlocked A tap -> B + Space
                ["button 21 0 1", "button 21 0 0"],  # step 2: locked stock A without HID (2-1)
                ["button 21 20 1", "button 21 20 0"],  # step 3: locked Left Trackpad Click -> PIN mode + attach 2-1
                ["button 21 11 1", "button 21 11 0"],  # step 4: locked PIN digit '1'
                ["button 21 4 1", "button 21 4 0", "button 21 0 1"],  # step 5: exit PIN + hold A across unlock
                [],  # step 6: unlock while A still held -> Gate suppresses (0x0000)
                ["button 21 0 0"],  # step 7: release A
                ["button 21 0 1", "button 21 0 0"],  # step 8: fresh A tap -> B + Space
            ],
        )
        (user_dir / "cursor").write_text("0", encoding="ascii")

        user_env = {
            k: v
            for k, v in os.environ.items()
            if not k.startswith(("SDL_", "Steam"))
        }
        user_env.update(
            APPDATA=str(user_dir),
            LOCALAPPDATA=str(user_dir),
            USERPROFILE=str(user_dir),
            PADRELAY_QA_DIR=str(user_dir),
            PADRELAY_SDL_SCRIPT=str(user_dir / "script"),
            PADRELAY_SDL_CURSOR=str(user_dir / "cursor"),
            PADRELAY_SDL_RUMBLE=str(user_dir / "motors"),
        )
        subprocess.run(
            [str(exe), "map", "a", "b", "--also", "key-32"],
            cwd=user_dir,
            env=user_env,
            check=True,
            capture_output=True,
            timeout=10,
        )
        revision = hashlib.sha256(
            (user_dir / "PadRelay-Next/preferences.json").read_bytes()
        ).digest()

        svc_env = {
            k: v
            for k, v in os.environ.items()
            if not k.startswith(("SDL_", "Steam"))
        }
        svc_env.update(
            PADRELAY_QA_DIR=str(svc_dir),
            PADRELAY_QA_SIGNIN_DIR=str(svc_dir),
            PADRELAY_SDL_SCRIPT=str(svc_dir / "script"),
            PADRELAY_SDL_CURSOR=str(svc_dir / "cursor"),
            PADRELAY_SDL_RUMBLE=str(svc_dir / "motors"),
        )

        with ExitStack() as stack:
            svc = stack.enter_context(
                subprocess.Popen(
                    [str(exe), "--qa-signin-loop"],
                    cwd=svc_dir,
                    env=svc_env,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                )
            )
            stack.callback(svc.kill)
            ws.until(
                "service ready",
                lambda: (
                    (_ for _ in ()).throw(
                        AssertionError(
                            f"Service exited ({svc.returncode}): {svc.stderr.read().decode(errors='replace')}"
                        )
                    )
                    if svc.poll() is not None
                    else (svc_dir / "service_ready").exists()
                ),
            )

            # 1a. Pre-login: service attaches virtual Xbox 360 and relays stock A (0x1000).
            svc_pad = ws.Xbox(stack, svc_dir, 1, attempt=0)
            svc_pad.expect(0x0000)
            ws.advance_cursor(svc_dir, 1)
            svc_pad.expect(0x1000)
            ws.advance_cursor(svc_dir, 2)
            svc_pad.expect(0x0000)
            assert [name for _, name in ws.rows(svc_dir / "attached")] == [b"1-1"], (
                "Sign-in HID attached eagerly before trackpad/PIN activity"
            )
            assert not (svc_dir / "desktop").exists(), "Pre-login service injected desktop keys"
            print("1a. Pre-login stock Xbox A verified without eager 2-1 attach or desktop injection.")

            # 1b. D-pad navigates Xbox Left Stick highlight (no Xbox D-pad bits), and Guide is suppressed.
            ws.advance_cursor(svc_dir, 3)
            expect_xbox_state(svc_pad, buttons=0x0000, ly=32766)
            ws.advance_cursor(svc_dir, 4)
            expect_xbox_state(svc_pad, buttons=0x0000, lx=32767)
            ws.advance_cursor(svc_dir, 5)
            expect_xbox_state(svc_pad, buttons=0x0000)
            ws.advance_cursor(svc_dir, 6)
            expect_xbox_state(svc_pad, buttons=0x0000)
            assert [name for _, name in ws.rows(svc_dir / "attached")] == [b"1-1"], (
                "D-pad/Guide attached sign-in HID unexpectedly"
            )
            print("1b. D-pad -> Left Stick highlight navigation and Guide suppression verified.")

            # 1c. R2 left-clicks on HID bus 2-1 without emitting Xbox RT.
            ws.advance_cursor(svc_dir, 7)
            svc_hid = SignInHid(stack, svc_dir, attempt=0)
            assert svc_hid.read_ep2() == (1, 0, 0)
            expect_xbox_state(svc_pad, buttons=0x0000, rt=0)
            ws.advance_cursor(svc_dir, 8)
            assert svc_hid.read_ep2() == (0, 0, 0)
            expect_xbox_state(svc_pad, buttons=0x0000, rt=0)
            print("1c. R2 left-click verified on HID bus 2-1 with Xbox RT suppressed.")

            # 1d. Right Trackpad swipe + click emits mouse motion + left click.
            ws.advance_cursor(svc_dir, 9)
            seen_dx = 0
            seen_click = False
            last_buttons = 0
            while True:
                buttons, dx, _dy = svc_hid.read_ep2()
                seen_dx += dx
                if buttons & 1:
                    seen_click = True
                last_buttons = buttons
                if seen_dx > 0 and seen_click and last_buttons == 0:
                    break
            print(f"1d. Right Trackpad swipe (dx={seen_dx}) + click verified on HID bus 2-1.")

            # 1e. Quick (...) toggles Windows On-Screen Keyboard (Win+Ctrl+O).
            ws.advance_cursor(svc_dir, 10)
            assert svc_hid.read_ep1() == bytes([0x09, 0, 0x00, 0, 0, 0, 0, 0])
            assert svc_hid.read_ep1() == bytes([0x09, 0, 0x12, 0, 0, 0, 0, 0])
            assert svc_hid.read_ep1() == bytes([0x09, 0, 0x00, 0, 0, 0, 0, 0])
            assert svc_hid.read_ep1() == bytes(8)
            print("1e. Quick (...) emitted modifier-ordered Win+Ctrl+O On-Screen Keyboard toggle.")

            # 1f. Left Trackpad Click (20) enters Direct 0-9 PIN Mode with haptic confirmation.
            ws.advance_cursor(svc_dir, 11)
            ws.until("PIN mode rumble cue", lambda: len(ws.rows(svc_dir / "motors")) > 0)
            ws.advance_cursor(svc_dir, 12)
            for usage in (0x1E, 0x22, 0x26, 0x27, 0x2A, 0x28):
                assert svc_hid.read_ep1() == bytes([0, 0, usage, 0, 0, 0, 0, 0])
                assert svc_hid.read_ep1() == bytes(8)
            svc_pad.expect(0x0000)

            # Exit via Back (never leaks Xbox Back), then fresh A resumes Xbox 0x1000 -> 0x0000.
            ws.advance_cursor(svc_dir, 13)
            svc_pad.expect(0x0000)
            ws.advance_cursor(svc_dir, 14)
            svc_pad.expect(0x1000)
            svc_pad.expect(0x0000)
            assert not (svc_dir / "desktop").exists(), "Pre-login service injected Win32 SendInput"
            print("1f. Direct 0-9 PIN Mode, rumble cue, and clean Xbox resumption verified.")

            # 2. User signs in and starts relay -> service yields & detaches both 1-1 and 2-1.
            write_state(svc_dir / "console_state", "unlocked")
            relay = stack.enter_context(
                subprocess.Popen(
                    [str(exe), "--relay"],
                    cwd=user_dir,
                    env=user_env,
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    text=True,
                    encoding="utf-8",
                )
            )
            stack.callback(relay.kill)
            notices: queue.Queue = queue.Queue()

            def read_notices() -> None:
                for line in relay.stdout:
                    notices.put(json.loads(line))
                notices.put(None)

            threading.Thread(target=read_notices, daemon=True).start()

            def wait(pred):
                deadline = time.monotonic() + 12
                while True:
                    item = notices.get(timeout=max(0.05, deadline - time.monotonic()))
                    if item is None or "Error" in item:
                        raise AssertionError(f"Relay failed: {item!r}")
                    if pred(item):
                        return item

            wait(lambda m: "Input" in m and m["Input"][0]["ids"][0] is not None)
            relay.stdin.write(json.dumps({"Play": [[0, 0, 0, 0], list(revision)]}) + "\n")
            relay.stdin.flush()
            wait(lambda m: m == "Started")

            # Service USB/IP connections (Xbox 1-1 and HID 2-1) must close on handoff.
            def detached(endpoint_fn):
                try:
                    endpoint_fn()
                    return False
                except (EOFError, OSError):
                    return True

            ws.until(
                "sign-in service to detach Xbox 1-1 and HID 2-1 on handoff",
                lambda: detached(svc_pad.transfer) and detached(svc_hid.read_ep1),
            )
            user_pad = ws.Xbox(stack, user_dir, 1, attempt=0)
            user_pad.expect(0x0000)

            ws.advance_cursor(user_dir, 1)
            user_pad.expect(0x2000)
            user_pad.expect(0x0000)
            assert len(ws.rows(user_dir / "desktop")) == 2
            print("2. Unlock handoff detached 1-1 & 2-1 and activated custom user remap.")

            # 3. Mid-game Win+L lock while user relay stays active: service stays idle,
            # user relay starts in stock Xbox A, then Direct PIN Mode attaches 2-1 on demand.
            write_state(svc_dir / "console_state", "signin")
            time.sleep(0.15)
            ws.advance_cursor(user_dir, 2)
            user_pad.expect(0x1000)
            user_pad.expect(0x0000)
            assert [name for _, name in ws.rows(user_dir / "attached")] == [b"1-1"]

            ws.advance_cursor(user_dir, 3)
            user_hid = SignInHid(stack, user_dir, attempt=0)
            ws.advance_cursor(user_dir, 4)
            assert user_hid.read_ep1() == bytes([0, 0, 0x1E, 0, 0, 0, 0, 0])
            assert user_hid.read_ep1() == bytes(8)

            # Exit PIN mode via Back and hold A across unlock.
            ws.advance_cursor(user_dir, 5)
            user_pad.expect(0x1000)
            assert len(ws.rows(svc_dir / "attached")) == 2, "Service attached during user Win+L lock"
            assert len(ws.rows(user_dir / "desktop")) == 2, "Custom desktop key fired during lock"
            print("3. Mid-game Win+L lock supported Xbox A and Direct PIN digit '1' without leaking keys.")

            # 4. Unlock detaches 2-1, Gate suppresses held A, and fresh A tap works again.
            write_state(svc_dir / "console_state", "unlocked")
            ws.until("user HID 2-1 to detach on unlock", lambda: detached(user_hid.read_ep1))
            ws.advance_cursor(user_dir, 6)
            user_pad.expect(0x0000)
            assert len(ws.rows(user_dir / "desktop")) == 2

            ws.advance_cursor(user_dir, 7)
            user_pad.expect(0x0000)
            ws.advance_cursor(user_dir, 8)
            user_pad.expect(0x2000)
            user_pad.expect(0x0000)
            assert len(ws.rows(user_dir / "desktop")) == 4
            print("4. Unlock detached 2-1, suppressed held A, and resumed custom user profile.")

            # Clean shutdown of service.
            (svc_dir / "stop_service").write_bytes(b"stop")
            assert svc.wait(timeout=5) == 0
            relay.stdin.close()
            assert relay.wait(timeout=5) == 0
            assert len(ws.rows(user_dir / "desktop")) == 4
            assert len(ws.rows(svc_dir / "attached")) == 2

    print("Windows multi-process sign-in & lock handoff checks passed.")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Tests require Python assertions.")
    if os.name != "nt":
        raise SystemExit("This test needs Windows.")
    verify()

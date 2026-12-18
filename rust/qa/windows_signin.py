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
import struct
import subprocess
import tempfile
import threading
import time
from contextlib import ExitStack
from pathlib import Path

import windows_session as ws

ROOT = Path(__file__).resolve().parents[1]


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
                ["button 11 0 1"],
                ["button 11 0 0"],
            ],
        )
        (svc_dir / "cursor").write_text("0", encoding="ascii")

        write_script(
            user_dir / "script",
            [
                ["add 21 0x28de 0x1302"],
                ["button 21 0 1", "button 21 0 0"],  # step 1: unlocked A tap -> B + Space
                ["button 21 0 1"],  # step 2: held A during Win+L lock -> stock A (0x1000)
                [],  # step 3: unlock while A still held -> Gate suppresses (0x0000)
                ["button 21 0 0"],  # step 4: release A
                ["button 21 0 1", "button 21 0 0"],  # step 5: fresh A tap -> B + Space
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

            # 1. Pre-login: service attaches virtual Xbox 360 and relays stock A (0x1000).
            svc_pad = ws.Xbox(stack, svc_dir, 1, attempt=0)
            svc_pad.expect(0x0000)
            ws.advance_cursor(svc_dir, 1)
            svc_pad.expect(0x1000)
            ws.advance_cursor(svc_dir, 2)
            svc_pad.expect(0x0000)
            assert not (svc_dir / "desktop").exists(), "Pre-login service injected desktop keys"
            print("1. Pre-login stock Xbox A verified without desktop input.")

            # 2. User signs in and starts relay -> service yields & detaches cleanly.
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

            # Service USB/IP connection must be closed upon handoff; user opens slot 0.
            def svc_detached():
                try:
                    svc_pad.transfer()
                    return False
                except (EOFError, OSError):
                    return True

            ws.until("sign-in service to detach USB/IP slot on handoff", svc_detached)
            user_pad = ws.Xbox(stack, user_dir, 1, attempt=0)
            user_pad.expect(0x0000)

            ws.advance_cursor(user_dir, 1)
            user_pad.expect(0x2000)
            user_pad.expect(0x0000)
            assert len(ws.rows(user_dir / "desktop")) == 2
            print("2. Unlock handoff detached service slot and activated custom user remap.")

            # 3. Mid-game Win+L lock while user relay stays active: service stays idle
            # and user relay temporarily switches to stock Xbox A with zero key output.
            write_state(svc_dir / "console_state", "signin")
            time.sleep(0.15)
            ws.advance_cursor(user_dir, 2)
            user_pad.expect(0x1000)
            assert len(ws.rows(svc_dir / "attached")) == 1, "Service attached duplicate pad during lock"
            assert len(ws.rows(user_dir / "attached")) == 1, "User pad disconnected during lock"
            assert len(ws.rows(user_dir / "desktop")) == 2, "Custom desktop key fired during lock"
            print("3. Mid-game Win+L lock used stock Xbox A without dropping controller or leaking keys.")

            # 4. Unlock while A is still held -> Gate suppresses held PIN press, then fresh press works.
            write_state(svc_dir / "console_state", "unlocked")
            ws.advance_cursor(user_dir, 3)
            user_pad.expect(0x0000)
            assert len(ws.rows(user_dir / "desktop")) == 2

            ws.advance_cursor(user_dir, 4)
            user_pad.expect(0x0000)
            ws.advance_cursor(user_dir, 5)
            user_pad.expect(0x2000)
            user_pad.expect(0x0000)
            assert len(ws.rows(user_dir / "desktop")) == 4
            print("4. Unlock suppressed still-held PIN button and resumed custom user profile.")

            # Clean shutdown of service.
            (svc_dir / "stop_service").write_bytes(b"stop")
            assert svc.wait(timeout=5) == 0
            relay.stdin.close()
            assert relay.wait(timeout=5) == 0
            assert len(ws.rows(user_dir / "desktop")) == 4
            assert len(ws.rows(svc_dir / "attached")) == 1

    print("Windows multi-process sign-in & lock handoff checks passed.")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Tests require Python assertions.")
    if os.name != "nt":
        raise SystemExit("This test needs Windows.")
    verify()

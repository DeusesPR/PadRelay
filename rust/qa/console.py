"""Exercise the terminal tools from an extracted package without touching devices."""

import json
import os
import re
import subprocess
import sys
import tempfile
from collections.abc import Callable
from pathlib import Path


def terminal(executable: Path, directory: Path) -> Callable[..., str]:
    # Only offline commands are allowed here. A real run needs the separate
    # guest test, even if there are no controllers connected to the build PC.
    env = os.environ.copy()
    for name in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME"):
        env[name] = str(directory)
    env.pop("PADRELAY_NEXT_ROOT", None)

    def run(*args: str, script: str = "") -> str:
        result = subprocess.run(
            [executable, *args],
            check=False,
            cwd=directory,
            env=env,
            input=script,
            encoding="utf-8",
            capture_output=True,
            timeout=30,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        if result.returncode:
            raise RuntimeError(f"Terminal {args[0]} failed. {result.stderr}")
        return result.stdout

    return run


def verify(executable: Path, directory: Path) -> None:
    run = terminal(executable, directory)
    if not re.match(r"^PadRelay \d+\.\d+\.\d+\b", run("--version")):
        raise RuntimeError("Unexpected terminal version.")
    if not run("sign-in", "status").startswith("sign-in: "):
        raise RuntimeError("Unexpected sign-in status output.")
    name = "Travel layout.json"
    run("map", "l4", "x", "--profile", name)
    run("validate", name)
    # A saved launch option must still run an ordinary command when no
    # controller session is active, including paths with spaces and stdin.
    run(
        "launch",
        "--",
        str(executable),
        "simulate",
        "--profile",
        name,
        "--script",
        "-",
        script="press l4\nexpect_btn x 1\nrelease l4\nexpect_btn x 0\n",
    )
    lines = run(
        "preview", "--offline", "--profile", name, script="down l4\nup l4\nquit\n"
    ).splitlines()
    outputs = [json.loads(line)["outputs"] for line in lines]
    if outputs != [[], ["Xbox X"], []]:
        raise RuntimeError(f"Unexpected terminal preview. {outputs}")
    if (directory / "PadRelay-Next" / "preferences.json").exists():
        raise RuntimeError("Testing a portable layout changed the private library.")
    run("import", name, "--apply")
    run("export", "Exported copy.json")
    run("simulate", "--script", "-", script="down l4\nexpect_btn x 1\n")
    run(
        "simulate",
        "--script",
        "-",
        "--profile",
        "Exported copy.json",
        script="down l4\nexpect_btn x 1\n",
    )
    print("Packaged terminal mapping, preview, import and export passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="PadRelay terminal ") as root:
        verify(Path(sys.argv[1]).resolve(strict=True), Path(root))

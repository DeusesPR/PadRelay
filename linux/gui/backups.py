"""Local 3-slot rolling profile backups and GTK3 restore dialog for PadRelay Linux.

Supports both the default profile (`profile.conf`) and per-game profiles
(`games/<game_id>.conf`), keeping up to 3 validated, deduplicated working saves
per profile locally on disk and preserving any unreadable/corrupted profile file
byte-for-byte before overwriting it.

Public API:
- `save(path: Path, text: str, validate: Callable[[str], str]) -> str`
- `restore(parent, path: Path, validate: Callable[[str], str]) -> str | None`

Safety & privacy invariants:
- Validation is delegated to `validate(text) -> normalized_str` before any write.
- Never stores unvalidated or corrupted text in the rolling backup slots.
- Preserves pre-existing valid files before their first overwrite, and preserves
  corrupted files as unique `corrupt-*.bak` copies that rotation never deletes.
- Rejects symlinks, non-regular files (FIFOs/devices/directories), NUL bytes,
  oversized inputs, and hardlinked `.bak` files (`st_nlink != 1`).
- `restore()` stages and returns the validated normalized `.conf` string (or
  `None` on cancel) without silently overwriting the live profile on disk, and
  never offers export controls.
"""

from __future__ import annotations

import configparser
from dataclasses import dataclass
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import tempfile
import time
from typing import Any, Callable, Dict, List, Optional, Sequence, Tuple

MAX_BACKUPS = 3
MAX_BACKUP_BYTES = 1024 * 1024               # 1 MiB upper bound per profile/backup
MAX_CORRUPT_PRESERVE_BYTES = 16 * 1024 * 1024  # 16 MiB cap for byte-for-byte corrupt preservation
MAX_GAMES_META_BYTES = 2 * 1024 * 1024

BACKUP_DIR_NAME = "backups"
BACKUP_PREFIX = "backup-"
CORRUPT_PREFIX = "corrupt-"
BACKUP_EXT = ".bak"

_SIMPLE_CONF_STEM_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$")
_BACKUP_FILENAME_RE = re.compile(r"^backup-(\d{1,16})-(\d{8}-\d{6})\.bak$", re.IGNORECASE)

_KNOWN_BUTTON_LABELS: Dict[str, str] = {
    "a": "A",
    "b": "B",
    "x": "X",
    "y": "Y",
    "lb": "Left bumper",
    "rb": "Right bumper",
    "ls": "Left stick click",
    "rs": "Right stick click",
    "back": "View",
    "start": "Menu",
    "guide": "Steam button",
    "up": "D-pad up",
    "down": "D-pad down",
    "left": "D-pad left",
    "right": "D-pad right",
    "r4": "R4",
    "l4": "L4",
    "r5": "R5",
    "l5": "L5",
    "quick": "Quick access",
    "rpad-click": "Right pad click",
    "lpad-click": "Left pad click",
    "lt": "L2 full pull",
    "rt": "R2 full pull",
    "lt-soft": "L2 soft pull",
    "rt-soft": "R2 soft pull",
    "lpad-touch": "Left pad touch",
    "rpad-touch": "Right pad touch",
    "ls-touch": "Left stick touch",
    "rs-touch": "Right stick touch",
    "lg-touch": "Left grip touch",
    "rg-touch": "Right grip touch",
    "lpad-up": "Left pad D-pad up",
    "lpad-down": "Left pad D-pad down",
    "lpad-left": "Left pad D-pad left",
    "lpad-right": "Left pad D-pad right",
    "rpad-up": "Right pad D-pad up",
    "rpad-down": "Right pad D-pad down",
    "rpad-left": "Right pad D-pad left",
    "rpad-right": "Right pad D-pad right",
    "ls-up": "Left stick up",
    "ls-down": "Left stick down",
    "ls-left": "Left stick left",
    "ls-right": "Left stick right",
    "rs-up": "Right stick up",
    "rs-down": "Right stick down",
    "rs-left": "Right stick left",
    "rs-right": "Right stick right",
}

_KNOWN_AXIS_LABELS: Dict[str, str] = {
    "left-stick": "Left stick",
    "right-stick": "Right stick",
    "left-trigger": "Left trigger",
    "right-trigger": "Right trigger",
    "left-pad": "Left trackpad",
    "right-pad": "Right trackpad",
    "gyro": "Gyro",
}

_DEFAULT_XBOX_PASSTHROUGH: Dict[str, str] = {
    "a": "a",
    "b": "b",
    "x": "x",
    "y": "y",
    "lb": "lb",
    "rb": "rb",
    "ls": "ls",
    "rs": "rs",
    "back": "back",
    "start": "start",
    "guide": "guide",
    "up": "up",
    "down": "down",
    "left": "left",
    "right": "right",
    "lpad-up": "up",
    "lpad-down": "down",
    "lpad-left": "left",
    "lpad-right": "right",
    "rpad-up": "up",
    "rpad-down": "down",
    "rpad-left": "left",
    "rpad-right": "right",
    "ls-up": "up",
    "ls-down": "down",
    "ls-left": "left",
    "ls-right": "right",
    "rs-up": "up",
    "rs-down": "down",
    "rs-left": "left",
    "rs-right": "right",
}


class BackupError(ValueError):
    """Raised when a profile or backup path/payload is unsafe or unreadable."""


@dataclass
class BackupEntry:
    """A validated local rolling backup snapshot for a single profile."""

    path: Path
    seq: int
    saved_at: float
    normalized: str

    @property
    def timestamp_str(self) -> str:
        try:
            dt = datetime.fromtimestamp(self.saved_at)
        except (OSError, OverflowError, ValueError):
            dt = datetime.fromtimestamp(0)
        return dt.strftime("%Y-%m-%d %H:%M:%S")


# ---------------------------------------------------------------------------
# Path & File Safety Helpers (No GTK dependency)
# ---------------------------------------------------------------------------

def _check_profile_path_syntax(path: Path) -> Path:
    if not isinstance(path, (Path, str)):
        raise BackupError("Profile path must be a Path.")
    p = Path(path)
    raw = str(p)
    if not raw or "\x00" in raw:
        raise BackupError("Invalid profile path.")
    name = p.name
    if not name or name in (".", "..") or "/" in name or "\\" in name:
        raise BackupError("Profile path must name a regular file.")
    return p


def _check_existing_target_regular(path: Path) -> Optional[os.stat_result]:
    """Return lstat result if `path` exists as a regular non-symlink file, None if absent."""
    try:
        st = os.lstat(str(path))
    except FileNotFoundError:
        return None
    except OSError as exc:
        raise BackupError(f"Could not inspect profile path: {exc.strerror or exc}") from exc

    if stat.S_ISLNK(st.st_mode):
        raise BackupError("Refusing to read or overwrite a symbolic link.")
    if not stat.S_ISREG(st.st_mode):
        raise BackupError("Profile path is not a regular local file.")
    return st


def _slot_dir_name(filename: str) -> str:
    """Derive a collision-free, non-`.conf` backup slot directory name for `filename`."""
    p = Path(filename)
    if p.suffix.lower() == ".conf" and _SIMPLE_CONF_STEM_RE.fullmatch(p.stem):
        return p.stem
    safe_stem = re.sub(r"[^A-Za-z0-9._-]+", "_", p.stem or p.name).strip("._-")[:40] or "profile"
    digest = hashlib.sha256(filename.encode("utf-8")).hexdigest()[:10]
    return f"_custom.{safe_stem}.{digest}"


def backup_dir(path: Path) -> Path:
    """Return the dedicated per-profile backup directory for `path`."""
    p = _check_profile_path_syntax(path)
    return p.parent / BACKUP_DIR_NAME / _slot_dir_name(p.name)


def _check_safe_existing_dir(directory: Path) -> bool:
    """Return True if `directory` exists as a real non-symlink directory."""
    try:
        st = os.lstat(str(directory))
    except FileNotFoundError:
        return False
    except OSError as exc:
        raise BackupError(f"Could not access backup folder: {exc.strerror or exc}") from exc
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
        raise BackupError("Local backups path is unsafe (not a real directory).")
    return True


def _ensure_backup_slot_dir(path: Path) -> Path:
    """Ensure `<parent>/backups/<slot>` exists safely with mode 0o700 and no symlinks."""
    p = _check_profile_path_syntax(path)
    parent = p.parent
    if os.path.lexists(str(parent)):
        try:
            pst = os.lstat(str(parent))
        except OSError as exc:
            raise BackupError(f"Could not access profile folder: {exc.strerror or exc}") from exc
        if stat.S_ISLNK(pst.st_mode):
            raise BackupError("Profile parent folder cannot be a symbolic link.")
        if not stat.S_ISDIR(pst.st_mode):
            raise BackupError("Profile parent path is not a directory.")
    else:
        try:
            parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        except OSError as exc:
            raise BackupError(f"Could not create profile folder: {exc.strerror or exc}") from exc

    b_root = parent / BACKUP_DIR_NAME
    if not _check_safe_existing_dir(b_root):
        try:
            b_root.mkdir(mode=0o700, exist_ok=True)
        except OSError as exc:
            raise BackupError(f"Could not create backups folder: {exc.strerror or exc}") from exc
        _check_safe_existing_dir(b_root)

    slot = b_root / _slot_dir_name(p.name)
    if not _check_safe_existing_dir(slot):
        try:
            slot.mkdir(mode=0o700, exist_ok=True)
        except OSError as exc:
            raise BackupError(f"Could not create profile backup slot: {exc.strerror or exc}") from exc
        _check_safe_existing_dir(slot)

    return slot


def _open_regular_readonly(file_path: Path, *, allow_hardlinks: bool) -> Tuple[int, os.stat_result]:
    """Open a regular non-symlink local file without blocking on FIFOs."""
    try:
        lst = os.lstat(str(file_path))
    except FileNotFoundError:
        raise
    except OSError as exc:
        raise BackupError(f"Could not inspect file: {exc.strerror or exc}") from exc

    if stat.S_ISLNK(lst.st_mode) or not stat.S_ISREG(lst.st_mode):
        raise BackupError("File is not a regular non-symlink local file.")

    flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_NOFOLLOW", 0)
    try:
        fd = os.open(str(file_path), flags)
    except FileNotFoundError:
        raise
    except OSError as exc:
        raise BackupError(f"Could not open file: {exc.strerror or exc}") from exc

    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode):
            raise BackupError("Opened descriptor is not a regular file.")
        if not allow_hardlinks and st.st_nlink != 1:
            raise BackupError("Refusing hardlinked backup file.")
        return fd, st
    except Exception:
        os.close(fd)
        raise


def _read_bounded_fd(fd: int, max_bytes: int) -> bytes:
    chunks: List[bytes] = []
    total = 0
    while True:
        chunk = os.read(fd, min(65536, max_bytes - total + 1))
        if not chunk:
            break
        total += len(chunk)
        if total > max_bytes:
            raise BackupError("File exceeds maximum profile size limit.")
        chunks.append(chunk)
    return b"".join(chunks)


def _read_regular_text(file_path: Path, *, allow_hardlinks: bool) -> Tuple[str, os.stat_result]:
    fd, st = _open_regular_readonly(file_path, allow_hardlinks=allow_hardlinks)
    try:
        if st.st_size < 0 or st.st_size > MAX_BACKUP_BYTES:
            raise BackupError("File exceeds maximum profile size limit.")
        raw = _read_bounded_fd(fd, MAX_BACKUP_BYTES)
    finally:
        os.close(fd)

    if b"\x00" in raw:
        raise BackupError("File contains binary/NUL bytes.")
    try:
        return raw.decode("utf-8"), st
    except UnicodeDecodeError as exc:
        raise BackupError("File is not valid UTF-8 text.") from exc


def _write_atomic_bytes(dest: Path, data: bytes, mode: int = 0o600) -> None:
    parent = dest.parent
    fd, tmp_name = tempfile.mkstemp(prefix=".padrelay-bak-", suffix=".tmp", dir=str(parent))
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
        os.replace(str(tmp_path), str(dest))
    except Exception as exc:
        try:
            tmp_path.unlink()
        except OSError:
            pass
        raise BackupError(f"Could not write file atomically: {exc}") from exc


def _run_validate(text: str, validate: Callable[[str], str]) -> str:
    if not callable(validate):
        raise TypeError("validate must be a callable accepting profile text and returning normalized text")
    if not isinstance(text, str):
        raise BackupError("Profile text must be a string.")
    if "\x00" in text:
        raise BackupError("Profile text contains invalid NUL bytes.")
    if len(text.encode("utf-8")) > MAX_BACKUP_BYTES:
        raise BackupError("Profile text exceeds maximum size limit (1 MiB).")

    normalized = validate(text)
    if not isinstance(normalized, str) or not normalized.strip() or "\x00" in normalized:
        raise BackupError("Validator did not return valid normalized profile text.")
    if len(normalized.encode("utf-8")) > MAX_BACKUP_BYTES:
        raise BackupError("Normalized profile text exceeds maximum size limit (1 MiB).")
    return normalized


def parse_backup_filename(name: str) -> Optional[int]:
    """Return the positive sequence number for `backup-<seq>-<stamp>.bak`, or None."""
    m = _BACKUP_FILENAME_RE.fullmatch(name)
    if not m:
        return None
    seq = int(m.group(1))
    return seq if seq > 0 else None


def format_backup_filename(seq: int, saved_at: float) -> str:
    try:
        stamp = datetime.fromtimestamp(saved_at).strftime("%Y%m%d-%H%M%S")
    except (OSError, OverflowError, ValueError):
        stamp = "19700101-000000"
    return f"{BACKUP_PREFIX}{seq:08d}-{stamp}{BACKUP_EXT}"


def _highest_backup_seq(slot_dir: Path) -> int:
    try:
        names = os.listdir(str(slot_dir))
    except OSError:
        return 0
    highest = 0
    for name in names:
        seq = parse_backup_filename(name)
        if seq is not None and seq > highest:
            highest = seq
    return highest


def _list_all_valid_backups(path: Path, validate: Callable[[str], str]) -> List[BackupEntry]:
    """List all valid, non-symlink, single-link backups for `path` ordered newest first."""
    if not callable(validate):
        raise TypeError("validate must be callable")
    p = _check_profile_path_syntax(path)
    b_root = p.parent / BACKUP_DIR_NAME
    slot = b_root / _slot_dir_name(p.name)
    try:
        if not _check_safe_existing_dir(b_root) or not _check_safe_existing_dir(slot):
            return []
    except BackupError:
        return []

    try:
        entries = list(os.scandir(str(slot)))
    except OSError:
        return []

    candidates: List[Tuple[int, str, Path]] = []
    for entry in entries:
        seq = parse_backup_filename(entry.name)
        if seq is None:
            continue
        try:
            if not entry.is_file(follow_symlinks=False):
                continue
        except OSError:
            continue
        candidates.append((seq, entry.name, Path(entry.path)))

    # Newest sequence number first
    candidates.sort(key=lambda item: (item[0], item[1]), reverse=True)

    valid: List[BackupEntry] = []
    for seq, _name, bpath in candidates:
        try:
            raw_text, st = _read_regular_text(bpath, allow_hardlinks=False)
            norm = _run_validate(raw_text, validate)
        except Exception:
            continue
        valid.append(BackupEntry(path=bpath, seq=seq, saved_at=st.st_mtime, normalized=norm))
    return valid


def list_backups(path: Path, validate: Callable[[str], str]) -> List[BackupEntry]:
    """Return up to `MAX_BACKUPS` (3) valid rolling backups for `path`, newest first."""
    return _list_all_valid_backups(path, validate)[:MAX_BACKUPS]


def list_corrupt_backups(path: Path) -> List[Path]:
    """Return preserved `corrupt-*.bak` files for `path`, sorted by name."""
    p = _check_profile_path_syntax(path)
    slot = backup_dir(p)
    try:
        if not _check_safe_existing_dir(p.parent / BACKUP_DIR_NAME) or not _check_safe_existing_dir(slot):
            return []
        entries = list(os.scandir(str(slot)))
    except (BackupError, OSError):
        return []

    out: List[Path] = []
    for entry in entries:
        lower = entry.name.lower()
        if lower.startswith(CORRUPT_PREFIX) and lower.endswith(BACKUP_EXT):
            try:
                if entry.is_file(follow_symlinks=False):
                    out.append(Path(entry.path))
            except OSError:
                continue
    out.sort(key=lambda item: item.name)
    return out


def _preserve_corrupt_profile(path: Path) -> Path:
    """Copy an unreadable/corrupted regular profile byte-for-byte into `corrupt-*.bak`."""
    fd, st = _open_regular_readonly(path, allow_hardlinks=True)
    try:
        if st.st_size < 0 or st.st_size > MAX_CORRUPT_PRESERVE_BYTES:
            raise BackupError("Corrupted profile exceeds preservation size limit (16 MiB).")
        slot = _ensure_backup_slot_dir(path)
        stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
        for attempt in range(1, 10000):
            dst = slot / f"{CORRUPT_PREFIX}{stamp}-{attempt:02d}{BACKUP_EXT}"
            flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0)
            try:
                out_fd = os.open(str(dst), flags, 0o600)
            except FileExistsError:
                continue
            except OSError as exc:
                raise BackupError(f"Could not preserve unreadable profile: {exc.strerror or exc}") from exc

            total = 0
            ok = False
            try:
                while True:
                    chunk = os.read(fd, 65536)
                    if not chunk:
                        break
                    total += len(chunk)
                    if total > MAX_CORRUPT_PRESERVE_BYTES:
                        raise BackupError("Corrupted profile exceeds preservation size limit (16 MiB).")
                    view = memoryview(chunk)
                    written = 0
                    while written < len(chunk):
                        n = os.write(out_fd, view[written:])
                        if n <= 0:
                            raise BackupError("Short write while preserving unreadable profile.")
                        written += n
                os.fsync(out_fd)
                ok = True
            finally:
                os.close(out_fd)
                if not ok:
                    try:
                        dst.unlink()
                    except OSError:
                        pass
            return dst
    finally:
        os.close(fd)

    raise BackupError("Could not allocate unique preservation file for unreadable profile.")


def _write_backup_snapshot(
    path: Path,
    normalized: str,
    validate: Callable[[str], str],
    *,
    saved_at: Optional[float] = None,
) -> None:
    """Record a validated snapshot in the 3-slot rolling window (deduplicating consecutive matches)."""
    slot = _ensure_backup_slot_dir(path)
    existing = _list_all_valid_backups(path, validate)
    if existing and existing[0].normalized == normalized:
        for old in existing[MAX_BACKUPS:]:
            try:
                old.path.unlink()
            except OSError:
                pass
        return

    when = time.time() if saved_at is None else float(saved_at)
    seq = _highest_backup_seq(slot) + 1
    dest = slot / format_backup_filename(seq, when)
    _write_atomic_bytes(dest, normalized.encode("utf-8"), mode=0o600)
    try:
        os.utime(str(dest), (when, when))
    except OSError:
        pass

    valid = _list_all_valid_backups(path, validate)
    for old in valid[MAX_BACKUPS:]:
        try:
            old.path.unlink()
        except OSError:
            pass


def _prepare_before_save(path: Path, validate: Callable[[str], str]) -> None:
    """Back up an unrecorded pre-existing valid profile, or preserve a corrupted original."""
    st = _check_existing_target_regular(path)
    if st is None:
        return

    prev_norm: Optional[str] = None
    prev_mtime = st.st_mtime
    try:
        raw_text, rst = _read_regular_text(path, allow_hardlinks=True)
        prev_mtime = rst.st_mtime
        prev_norm = _run_validate(raw_text, validate)
    except Exception:
        prev_norm = None

    if prev_norm is not None:
        _write_backup_snapshot(path, prev_norm, validate, saved_at=prev_mtime)
        return

    # Existing file is corrupted/unreadable — preserve byte-for-byte before overwriting.
    _preserve_corrupt_profile(path)


def save(path: Path, text: str, validate: Callable[[str], str]) -> str:
    """Validate `text`, atomically save `path`, and maintain 3 rolling backups.

    Args:
        path: Target `.conf` profile path (default `profile.conf` or `games/<id>.conf`).
        text: Candidate `.conf` text to validate and write.
        validate: `validate(text) -> normalized_str` callable that raises on invalid input.

    Returns:
        The normalized `.conf` string returned by `validate(text)`.
    """
    p = _check_profile_path_syntax(path)
    existing_st = _check_existing_target_regular(p)
    normalized = _run_validate(text, validate)

    # Ensure backup storage is safe and capture/preserve any pre-existing file BEFORE overwriting `p`.
    _ensure_backup_slot_dir(p)
    _prepare_before_save(p, validate)

    file_mode = (existing_st.st_mode & 0o777) if existing_st is not None else 0o600
    if file_mode == 0:
        file_mode = 0o600
    _write_atomic_bytes(p, normalized.encode("utf-8"), mode=file_mode)
    _write_backup_snapshot(p, normalized, validate, saved_at=time.time())
    return normalized


# ---------------------------------------------------------------------------
# Profile Context & Human-Readable Backup Summary
# ---------------------------------------------------------------------------

def describe_profile_target(path: Path) -> Tuple[str, str]:
    """Return `(kind_badge, display_subtitle)` for default vs game profiles without leaking paths."""
    p = Path(path)
    if p.parent.name == "games" and p.suffix.lower() == ".conf":
        game_id = p.stem
        display_name = game_id
        meta_path = p.parent.parent / "games.json"
        try:
            mst = os.lstat(str(meta_path))
            if stat.S_ISREG(mst.st_mode) and 0 < mst.st_size <= MAX_GAMES_META_BYTES:
                raw = json.loads(meta_path.read_text(encoding="utf-8", errors="replace"))
                games_map = raw.get("games") if isinstance(raw, dict) else None
                entry = games_map.get(game_id) if isinstance(games_map, dict) else None
                if isinstance(entry, dict) and isinstance(entry.get("name"), str):
                    cleaned = "".join(
                        ch for ch in entry["name"] if ord(ch) >= 0x20 and ord(ch) != 0x7F
                    )
                    cleaned = " ".join(cleaned.split())[:80]
                    if cleaned:
                        display_name = cleaned
        except (OSError, ValueError, TypeError):
            pass
        return ("GAME PROFILE", f"Game profile · {display_name}")

    if p.name.lower() == "profile.conf":
        return ("DEFAULT PROFILE", "Default profile")

    clean_stem = " ".join(
        "".join(ch for ch in (p.stem or p.name) if ord(ch) >= 0x20 and ord(ch) != 0x7F).split()
    )[:64] or "Profile"
    return ("PROFILE", f"Profile · {clean_stem}")


def _human_button_name(key: str) -> str:
    k = key.strip().lower()
    if k in _KNOWN_BUTTON_LABELS:
        return _KNOWN_BUTTON_LABELS[k]
    return k.replace("-", " ").capitalize()


def _format_single_action(token: str) -> str:
    dlow = token.strip().lower()
    if dlow in (
        "a", "b", "x", "y", "lb", "rb", "lt", "rt", "ls", "rs",
        "back", "start", "guide", "up", "down", "left", "right",
    ):
        return "Xbox " + (dlow.upper() if len(dlow) <= 2 else dlow.capitalize())
    if dlow == "open-editor":
        return "Open PadRelay editor"
    if dlow.startswith("key-"):
        return f"Keyboard ({token.strip()[4:]})"
    if dlow.startswith(("mouse-", "wheel-")):
        return dlow.replace("-", " ").capitalize()
    return token.strip()


def _human_output_desc(raw_val: str) -> str:
    parts = [part.strip() for part in raw_val.split(",") if part.strip()]
    if not parts or parts[0].lower() in ("none", "off", "unassigned"):
        return "Unassigned"
    dest_tokens = [tok.strip() for tok in parts[0].split("+") if tok.strip()]
    out_lbl = " + ".join(_format_single_action(tok) for tok in dest_tokens)
    rest = parts[1:]
    if not rest:
        return out_lbl
    mode = rest[0].lower()
    param = rest[1] if len(rest) > 1 else ""
    if mode in ("rapid", "rapid-held", "rapid-toggle"):
        mlbl = "Rapid (toggle)" if mode == "rapid-toggle" else "Rapid"
        return f"{out_lbl}  ·  {mlbl} ({param} Hz)" if param else f"{out_lbl}  ·  {mlbl}"
    if mode in ("tap", "long", "double"):
        mlbl = {"tap": "Tap", "long": "Long press", "double": "Double press"}[mode]
        return f"{out_lbl}  ·  {mlbl} ({param} ms)" if param else f"{out_lbl}  ·  {mlbl}"
    if mode == "press":
        return f"{out_lbl}  ·  Once on press"
    if mode == "release":
        return f"{out_lbl}  ·  Once on release"
    if mode == "press-release":
        return f"{out_lbl}  ·  Once on press & release"
    if mode == "toggle":
        return f"{out_lbl}  ·  Toggle"
    return out_lbl + "  ·  " + ", ".join(rest)


def summarize_normalized_conf(normalized: str) -> Dict[str, Any]:
    """Summarize a normalized `.conf` backup generically across all sections."""
    cfg = configparser.ConfigParser(interpolation=None)
    try:
        cfg.read_string(normalized)
    except configparser.Error:
        return {
            "profile_name": "Profile",
            "rumble_scale": "100",
            "custom_buttons": [],
            "axes": [],
            "sets": [],
            "subtitle": "Validated profile snapshot",
        }

    general = dict(cfg["general"]) if cfg.has_section("general") else {}
    prof_name = general.get("name", "default").strip() or "default"
    rumble = general.get("rumble_scale", "100").strip() or "100"

    custom_buttons: List[Tuple[str, str]] = []
    if cfg.has_section("buttons"):
        for k, v in cfg["buttons"].items():
            klow = k.strip().lower()
            vclean = v.strip()
            default_out = _DEFAULT_XBOX_PASSTHROUGH.get(klow, "none")
            if vclean.lower() != default_out:
                custom_buttons.append((_human_button_name(klow), _human_output_desc(vclean)))

    axes_rows: List[Tuple[str, str]] = []
    active_axes_count = 0
    for sec in cfg.sections():
        if sec.startswith("axis."):
            aid = sec[5:]
            adata = dict(cfg[sec])
            target = adata.get("target", "off").strip()
            albl = _KNOWN_AXIS_LABELS.get(aid, aid.replace("-", " ").capitalize())
            if target in ("off", "none", ""):
                axes_rows.append((albl, "Off"))
            else:
                active_axes_count += 1
                bits = [target.replace("-", " ").capitalize()]
                if aid == "gyro":
                    act = adata.get("activation", "always").strip() or "always"
                    bits.append("Always on" if act == "always" else f"Hold {_human_button_name(act)}")
                elif "deadzone" in adata:
                    bits.append(f"DZ {adata['deadzone'].strip()}%")
                if "sensitivity" in adata:
                    bits.append(f"Sens {adata['sensitivity'].strip()}%")
                curve = adata.get("curve", "linear").strip()
                if curve and curve != "linear":
                    bits.append(curve.capitalize())
                axes_rows.append((albl, "  ·  ".join(bits)))

    sets_rows: List[Dict[str, Any]] = []
    for sec in cfg.sections():
        if sec.startswith("set.") and ".axis." not in sec:
            sname = sec[4:]
            sdata = dict(cfg[sec])
            trig = sdata.get("trigger", "").strip()
            second = sdata.get("second", "").strip()
            hold_ms = sdata.get("hold_ms", sdata.get("hold-ms", "0")).strip()
            toggle = sdata.get("toggle", "false").strip().lower() in ("true", "1", "yes", "on")
            mode_word = "Toggle" if toggle else "Hold"
            trig_lbl = _human_button_name(trig) if trig else "shortcut"
            if second and second.lower() not in ("none", "off"):
                trig_lbl = f"{trig_lbl} + {_human_button_name(second)}"
            if hold_ms.isdigit() and int(hold_ms) > 0:
                trig_lbl = f"{trig_lbl}, {int(hold_ms)} ms"
            s_btns: List[Tuple[str, str]] = []
            for k, v in sdata.items():
                if k.lower() in ("trigger", "toggle") or k.lower() not in _KNOWN_BUTTON_LABELS and "=" in k:
                    continue
                if k.lower() in ("second", "hold_ms", "hold-ms"):
                    continue
                if k.lower() in _KNOWN_BUTTON_LABELS or "," in v or v.strip().lower() != "":
                    if k.lower() not in ("trigger", "toggle", "second", "hold_ms", "hold-ms"):
                        s_btns.append((_human_button_name(k), _human_output_desc(v)))
            s_axes: List[Tuple[str, str]] = []
            prefix = f"set.{sname}.axis."
            for ax_sec in cfg.sections():
                if ax_sec.startswith(prefix):
                    aid = ax_sec[len(prefix):]
                    t = cfg[ax_sec].get("target", "off").strip()
                    s_axes.append((
                        _KNOWN_AXIS_LABELS.get(aid, aid),
                        t.replace("-", " ").capitalize(),
                    ))
            sets_rows.append({
                "name": sname,
                "header": f"{sname}  ({mode_word} {trig_lbl})",
                "buttons": s_btns,
                "axes": s_axes,
            })

    parts: List[str] = []
    if custom_buttons:
        n = len(custom_buttons)
        parts.append(f"{n} custom button{'s' if n != 1 else ''}")
    if sets_rows:
        n = len(sets_rows)
        parts.append(f"{n} action set{'s' if n != 1 else ''}")
    if rumble != "100":
        parts.append(f"Rumble {rumble}%")
    if not parts:
        parts.append(f"{active_axes_count} active axes" if active_axes_count else "Standard controls")

    return {
        "profile_name": prof_name,
        "rumble_scale": rumble,
        "custom_buttons": custom_buttons,
        "axes": axes_rows,
        "sets": sets_rows,
        "subtitle": "  ·  ".join(parts),
    }


def _inspect_current_disk_state(path: Path, validate: Callable[[str], str]) -> Tuple[Optional[str], bool]:
    """Return `(current_normalized_or_None, is_corrupt_on_disk)` without modifying disk."""
    try:
        p = _check_profile_path_syntax(path)
        st = _check_existing_target_regular(p)
    except BackupError:
        return (None, True)
    if st is None:
        return (None, False)
    try:
        raw_text, _ = _read_regular_text(p, allow_hardlinks=True)
        norm = _run_validate(raw_text, validate)
        return (norm, False)
    except Exception:
        return (None, True)


# ---------------------------------------------------------------------------
# GTK3 Profile Backups Restore Dialog
# ---------------------------------------------------------------------------

_BACKUPS_CSS = b"""
.pr-backup-dialog,
.pr-backup-dialog > box {
    background-color: #101115;
    color: #f2f4f8;
}
.pr-backup-header {
    background-color: #191a20;
    border-bottom: 1px solid #2b2d37;
    padding: 14px 18px;
}
.pr-backup-card {
    background-color: #191a20;
    border: 1px solid #2b2d37;
    border-radius: 10px;
}
.pr-backup-sidebar {
    padding: 12px;
}
.pr-backup-preview {
    padding: 14px 16px;
}
.pr-backup-list,
.pr-backup-list list {
    background-color: #101115;
    border: 1px solid #262832;
    border-radius: 8px;
}
.pr-backup-list row {
    padding: 10px 12px;
    border-bottom: 1px solid #1d1f27;
}
.pr-backup-list row:selected {
    background-color: rgba(255, 112, 95, 0.20);
    border-left: 3px solid #ff705f;
}
.pr-backup-badge {
    font-size: 11px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: 999px;
    background-color: #262832;
    color: #c7ccd8;
}
.pr-backup-badge-accent {
    background-color: rgba(255, 112, 95, 0.22);
    color: #ff8e80;
}
.pr-backup-badge-ok {
    background-color: rgba(87, 211, 155, 0.18);
    color: #6ce0ad;
}
.pr-backup-badge-warn {
    background-color: rgba(255, 180, 84, 0.22);
    color: #ffc576;
}
.pr-backup-warn-box {
    background-color: rgba(255, 180, 84, 0.10);
    border: 1px solid rgba(255, 180, 84, 0.40);
    border-radius: 8px;
    padding: 10px 12px;
}
.pr-backup-textview,
.pr-backup-textview text {
    background-color: #101115;
    color: #e9ecf4;
    font-size: 13px;
}
.pr-backup-footer {
    background-color: #191a20;
    border-top: 1px solid #2b2d37;
    padding: 12px 18px;
}
"""

_BACKUPS_CSS_INSTALLED = False


def _require_gtk() -> Tuple[Any, Any, Any]:
    import gi

    gi.require_version("Gtk", "3.0")
    gi.require_version("Gdk", "3.0")
    from gi.repository import Gdk, Gtk, Pango

    global _BACKUPS_CSS_INSTALLED
    if not _BACKUPS_CSS_INSTALLED:
        screen = Gdk.Screen.get_default()
        if screen is not None:
            provider = Gtk.CssProvider()
            provider.load_from_data(_BACKUPS_CSS)
            Gtk.StyleContext.add_provider_for_screen(
                screen, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
            )
            _BACKUPS_CSS_INSTALLED = True
    return Gtk, Gdk, Pango


class BackupsDialog:
    """Modal GTK3 dialog for browsing and restoring one of the 3 rolling profile backups."""

    def __init__(
        self,
        parent: Any,
        path: Path,
        validate: Callable[[str], str],
        *,
        confirm_callback: Optional[Callable[[BackupEntry], bool]] = None,
    ) -> None:
        Gtk, _Gdk, Pango = _require_gtk()
        self._Gtk = Gtk
        self._Pango = Pango

        self._path = Path(path)
        self._validate = validate
        self._confirm_callback = confirm_callback
        self._kind_badge, self._profile_subtitle = describe_profile_target(self._path)
        self._current_saved, self._disk_corrupt = _inspect_current_disk_state(self._path, self._validate)
        self.backups: List[BackupEntry] = list_backups(self._path, self._validate)
        self.selected_index: int = -1
        self.chosen_text: Optional[str] = None

        transient = parent if isinstance(parent, Gtk.Window) else None
        self.dialog = Gtk.Dialog(
            title=f"PadRelay — Profile Backups ({self._profile_subtitle})",
            transient_for=transient,
            modal=True,
            destroy_with_parent=True,
        )
        self.dialog.set_default_size(780, 520)
        self.dialog.set_border_width(0)
        self.dialog.get_style_context().add_class("pr-backup-dialog")

        self._build_ui()
        self._populate_list()

    def _build_ui(self) -> None:
        Gtk = self._Gtk
        Pango = self._Pango
        content = self.dialog.get_content_area()
        content.set_spacing(0)
        content.set_border_width(0)

        # ---- Header ----
        header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        header.get_style_context().add_class("pr-backup-header")

        title_col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        heading_lbl = Gtk.Label(label="Profile Backups", xalign=0.0)
        heading_lbl.get_style_context().add_class("title")
        sub_lbl = Gtk.Label(
            label=f"{self._profile_subtitle}  —  last 3 working saves on this PC",
            xalign=0.0,
        )
        sub_lbl.get_style_context().add_class("dim-label")
        title_col.pack_start(heading_lbl, False, False, 0)
        title_col.pack_start(sub_lbl, False, False, 0)
        header.pack_start(title_col, True, True, 0)

        badges_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        badges_box.set_valign(Gtk.Align.CENTER)

        self.target_badge_lbl = Gtk.Label(label=self._kind_badge)
        self.target_badge_lbl.get_style_context().add_class("pr-backup-badge")
        self.target_badge_lbl.get_style_context().add_class("pr-backup-badge-accent")
        badges_box.pack_start(self.target_badge_lbl, False, False, 0)

        self.count_badge_lbl = Gtk.Label(label="")
        self.count_badge_lbl.get_style_context().add_class("pr-backup-badge")
        badges_box.pack_start(self.count_badge_lbl, False, False, 0)

        header.pack_end(badges_box, False, False, 0)
        content.pack_start(header, False, False, 0)

        # ---- Optional Corrupt-on-disk Recovery Banner ----
        if self._disk_corrupt:
            warn_wrap = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
            warn_wrap.set_margin_start(14)
            warn_wrap.set_margin_end(14)
            warn_wrap.set_margin_top(12)
            warn_wrap.get_style_context().add_class("pr-backup-warn-box")
            wt = Gtk.Label(
                label="Current profile file on disk could not be read",
                xalign=0.0,
            )
            wb = Gtk.Label(
                label=(
                    "Pick a known-good backup below to load into the editor. "
                    "When you save, PadRelay will keep a copy of the unreadable file in the local backups folder."
                ),
                xalign=0.0,
            )
            wb.set_line_wrap(True)
            wb.get_style_context().add_class("dim-label")
            warn_wrap.pack_start(wt, False, False, 0)
            warn_wrap.pack_start(wb, False, False, 0)
            self.corrupt_banner = warn_wrap
            content.pack_start(warn_wrap, False, False, 0)
        else:
            self.corrupt_banner = None

        # ---- Two-column Body ----
        body = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=14)
        body.set_border_width(14)

        # Left sidebar (backup slots list)
        sidebar = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        sidebar.set_size_request(280, -1)
        sidebar.get_style_context().add_class("pr-backup-card")
        sidebar.get_style_context().add_class("pr-backup-sidebar")

        slots_lbl = Gtk.Label(label="Saved Snapshots (Newest First)", xalign=0.0)
        slots_lbl.get_style_context().add_class("dim-label")
        sidebar.pack_start(slots_lbl, False, False, 0)

        list_scroll = Gtk.ScrolledWindow()
        list_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        list_scroll.set_shadow_type(Gtk.ShadowType.NONE)
        self.listbox = Gtk.ListBox()
        self.listbox.set_selection_mode(Gtk.SelectionMode.SINGLE)
        self.listbox.get_style_context().add_class("pr-backup-list")
        self.listbox.connect("row-selected", self._on_row_selected)
        list_scroll.add(self.listbox)
        sidebar.pack_start(list_scroll, True, True, 0)

        self.empty_lbl = Gtk.Label(
            label="No local backups yet.\nSave changes in the editor to create one.",
            xalign=0.5,
        )
        self.empty_lbl.set_justify(Gtk.Justification.CENTER)
        self.empty_lbl.set_line_wrap(True)
        self.empty_lbl.get_style_context().add_class("dim-label")
        sidebar.pack_start(self.empty_lbl, False, False, 6)

        body.pack_start(sidebar, False, False, 0)

        # Right preview pane
        preview = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        preview.get_style_context().add_class("pr-backup-card")
        preview.get_style_context().add_class("pr-backup-preview")

        phead = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.preview_title_lbl = Gtk.Label(label="", xalign=0.0)
        self.preview_title_lbl.get_style_context().add_class("title")
        self.preview_title_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        phead.pack_start(self.preview_title_lbl, True, True, 0)

        self.preview_badge_lbl = Gtk.Label(label="")
        self.preview_badge_lbl.get_style_context().add_class("pr-backup-badge")
        self.preview_badge_lbl.set_valign(Gtk.Align.CENTER)
        phead.pack_end(self.preview_badge_lbl, False, False, 0)
        preview.pack_start(phead, False, False, 0)

        self.preview_meta_lbl = Gtk.Label(label="", xalign=0.0)
        self.preview_meta_lbl.get_style_context().add_class("dim-label")
        self.preview_meta_lbl.set_line_wrap(True)
        preview.pack_start(self.preview_meta_lbl, False, False, 0)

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
        self.preview_view.get_style_context().add_class("pr-backup-textview")

        buf = self.preview_view.get_buffer()
        buf.create_tag("heading", weight=Pango.Weight.BOLD, foreground="#ff8e80")
        buf.create_tag("key", weight=Pango.Weight.SEMIBOLD, foreground="#eceef4")
        buf.create_tag("dim", foreground="#9aa0ae")

        text_scroll.add(self.preview_view)
        preview.pack_start(text_scroll, True, True, 0)

        body.pack_start(preview, True, True, 0)
        content.pack_start(body, True, True, 0)

        # ---- Footer (No export controls — backups are strictly local) ----
        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        footer.get_style_context().add_class("pr-backup-footer")

        self.status_lbl = Gtk.Label(
            label="Restoring loads controls into the editor. Click Save when ready to apply.",
            xalign=0.0,
        )
        self.status_lbl.get_style_context().add_class("dim-label")
        self.status_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        footer.pack_start(self.status_lbl, True, True, 0)

        self.cancel_btn = Gtk.Button(label="Cancel" if self._disk_corrupt else "Close")
        self.cancel_btn.connect("clicked", lambda *_: self.dialog.response(Gtk.ResponseType.CANCEL))
        footer.pack_end(self.cancel_btn, False, False, 0)

        self.restore_btn = Gtk.Button(label="Restore Backup")
        self.restore_btn.get_style_context().add_class("suggested-action")
        self.restore_btn.set_sensitive(False)
        self.restore_btn.connect("clicked", lambda *_: self.accept_selected())
        footer.pack_end(self.restore_btn, False, False, 0)

        content.pack_end(footer, False, False, 0)
        self.dialog.show_all()

    def _populate_list(self) -> None:
        Gtk = self._Gtk
        Pango = self._Pango
        for child in self.listbox.get_children():
            self.listbox.remove(child)

        n = len(self.backups)
        if n == 0:
            self.count_badge_lbl.set_text("No backups")
            self.empty_lbl.show()
            self.restore_btn.set_sensitive(False)
            self._render_empty_preview()
            self.cancel_btn.grab_focus()
            return

        self.empty_lbl.hide()
        self.count_badge_lbl.set_text("1 local backup" if n == 1 else f"{n} local backups")

        for idx, entry in enumerate(self.backups):
            summary = summarize_normalized_conf(entry.normalized)
            is_current = (
                self._current_saved is not None and entry.normalized == self._current_saved
            )

            row = Gtk.ListBoxRow()
            row._backup_index = idx  # type: ignore[attr-defined]
            vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)

            top_line = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            ts_lbl = Gtk.Label(label=entry.timestamp_str, xalign=0.0)
            ts_lbl.set_ellipsize(Pango.EllipsizeMode.END)
            top_line.pack_start(ts_lbl, True, True, 0)

            if is_current:
                b = Gtk.Label(label="CURRENT")
                b.get_style_context().add_class("pr-backup-badge")
                b.get_style_context().add_class("pr-backup-badge-ok")
                top_line.pack_end(b, False, False, 0)
            elif idx == 0:
                b = Gtk.Label(label="LATEST")
                b.get_style_context().add_class("pr-backup-badge")
                b.get_style_context().add_class("pr-backup-badge-accent")
                top_line.pack_end(b, False, False, 0)

            sub_lbl = Gtk.Label(label=summary["subtitle"], xalign=0.0)
            sub_lbl.get_style_context().add_class("dim-label")
            sub_lbl.set_ellipsize(Pango.EllipsizeMode.END)

            vbox.pack_start(top_line, False, False, 0)
            vbox.pack_start(sub_lbl, False, False, 0)
            row.add(vbox)
            row.show_all()
            self.listbox.add(row)

        first_row = self.listbox.get_row_at_index(0)
        if first_row is not None:
            self.listbox.select_row(first_row)
            self.select_backup(0)
        if self._disk_corrupt:
            # Keep Cancel focused by default when on-disk profile is unreadable
            self.cancel_btn.grab_focus()

    def _render_empty_preview(self) -> None:
        self.selected_index = -1
        self.preview_title_lbl.set_text("No local backups yet")
        self.preview_badge_lbl.set_text("EMPTY")
        self.preview_meta_lbl.set_text(self._profile_subtitle)
        buf = self.preview_view.get_buffer()
        buf.set_text(
            "PadRelay automatically keeps your last 3 valid saves for each profile "
            "(Default profile and every Game profile) locally on this PC.\n\n"
            "Save changes in the editor to record your first backup snapshot."
        )

    def _on_row_selected(self, _listbox: Any, row: Any) -> None:
        if row is None:
            return
        idx = getattr(row, "_backup_index", -1)
        self.select_backup(idx)

    def select_backup(self, index: int) -> None:
        if index < 0 or index >= len(self.backups):
            self.selected_index = -1
            self.restore_btn.set_sensitive(False)
            return

        self.selected_index = index
        row = self.listbox.get_row_at_index(index)
        if row is not None and self.listbox.get_selected_row() is not row:
            self.listbox.select_row(row)

        entry = self.backups[index]
        summary = summarize_normalized_conf(entry.normalized)
        is_current = (
            self._current_saved is not None and entry.normalized == self._current_saved
        )

        self.preview_title_lbl.set_text(
            "Latest backup" if index == 0 else f"Backup #{index + 1} ({entry.timestamp_str})"
        )
        self.preview_badge_lbl.set_text("CURRENT SAVE" if is_current else f"SLOT {index + 1} OF {len(self.backups)}")
        self.preview_meta_lbl.set_text(
            f"Saved {entry.timestamp_str}  ·  {self._profile_subtitle}  ·  {summary['subtitle']}"
        )

        buf = self.preview_view.get_buffer()
        buf.set_text("")

        def append(text: str, tag: Optional[str] = None) -> None:
            end_iter = buf.get_end_iter()
            if tag:
                buf.insert_with_tags_by_name(end_iter, text, tag)
            else:
                buf.insert(end_iter, text)

        append("SNAPSHOT DETAILS\n", "heading")
        append("  Target: ", "key")
        append(f"{self._profile_subtitle}\n")
        append("  Saved at: ", "key")
        append(f"{entry.timestamp_str}\n")
        append("  Profile name: ", "key")
        append(f"{summary['profile_name']}\n")
        append("  Rumble strength: ", "key")
        append(f"{summary['rumble_scale']}%\n\n")

        append("CUSTOM BUTTONS\n", "heading")
        if summary["custom_buttons"]:
            for btn_lbl, out_desc in summary["custom_buttons"]:
                append(f"  {btn_lbl}: ", "key")
                append(f"{out_desc}\n")
        else:
            append("  All buttons use standard Xbox 360 defaults.\n", "dim")
        append("\n")

        if summary["axes"]:
            append("AXES & GYRO\n", "heading")
            for ax_lbl, ax_desc in summary["axes"]:
                append(f"  {ax_lbl}: ", "key")
                append(f"{ax_desc}\n")
            append("\n")

        if summary["sets"]:
            append("ACTION SETS\n", "heading")
            for aset in summary["sets"]:
                append(f"  {aset['header']}\n", "key")
                if not aset["buttons"] and not aset["axes"]:
                    append("    (no overrides)\n", "dim")
                for b_lbl, b_desc in aset["buttons"]:
                    append(f"    {b_lbl} → {b_desc}\n")
                for a_lbl, a_desc in aset["axes"]:
                    append(f"    {a_lbl} → {a_desc}\n")
            append("\n")

        if self._disk_corrupt:
            append(
                "Note: Restoring loads this snapshot so you can inspect and save it. "
                "Saving will keep a copy of your unreadable file in the local backups folder.\n",
                "dim",
            )
        else:
            append(
                "Note: Restoring loads this snapshot into the editor draft. "
                "Click Save in the editor when you are ready to apply it.\n",
                "dim",
            )

        self.restore_btn.set_sensitive(True)

    def accept_selected(self) -> bool:
        """Re-verify the selected backup on disk via `validate` and stage it for return."""
        if self.selected_index < 0 or self.selected_index >= len(self.backups):
            return False
        entry = self.backups[self.selected_index]

        # Re-read and re-validate from disk right before accepting in case file changed.
        expected_slot = backup_dir(self._path)
        try:
            if not _check_safe_existing_dir(self._path.parent / BACKUP_DIR_NAME):
                raise BackupError("Backups folder is no longer available.")
            if not _check_safe_existing_dir(expected_slot):
                raise BackupError("Profile backup folder is no longer available.")
            if entry.path.parent.resolve() != expected_slot.resolve():
                raise BackupError("Backup file is outside expected backup folder.")
            raw_text, st = _read_regular_text(entry.path, allow_hardlinks=False)
            fresh_norm = _run_validate(raw_text, self._validate)
        except Exception:
            self.status_lbl.set_text("That backup file is no longer available or valid.")
            self.restore_btn.set_sensitive(False)
            return False

        verified_entry = BackupEntry(
            path=entry.path,
            seq=entry.seq,
            saved_at=st.st_mtime,
            normalized=fresh_norm,
        )
        if self._confirm_callback is not None and not self._confirm_callback(verified_entry):
            self.status_lbl.set_text("Restore cancelled.")
            return False

        self.chosen_text = fresh_norm
        self.dialog.response(self._Gtk.ResponseType.APPLY)
        return True

    def run(self) -> int:
        return int(self.dialog.run())

    def destroy(self) -> None:
        self.dialog.destroy()


def restore(
    parent: Any,
    path: Path,
    validate: Callable[[str], str],
) -> Optional[str]:
    """Open the modal GTK3 Profile Backups dialog for `path`.

    Args:
        parent: Parent `Gtk.Window` (or `None` in headless/startup contexts).
        path: Profile `.conf` path (`profile.conf` or `games/<id>.conf`).
        validate: `validate(text) -> normalized_str` callable (raises on invalid text).

    Returns:
        Validated normalized `.conf` text for the selected backup, or `None` if cancelled.
        Never modifies `path` on disk directly.
    """
    if not callable(validate):
        raise TypeError("validate must be callable")
    Gtk, _Gdk, _Pango = _require_gtk()
    dlg = BackupsDialog(parent, Path(path), validate)
    try:
        resp = dlg.run()
        if resp == Gtk.ResponseType.APPLY:
            return dlg.chosen_text
        return None
    finally:
        dlg.destroy()

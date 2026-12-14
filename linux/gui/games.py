"""Local game profile library, native GTK3 chooser dialog, and /proc matcher.

Stores game associations safely under a caller-provided root directory without
ever launching games. Process detection via ``/proc`` runs without GTK so it
can be polled efficiently from a worker thread.
"""

from __future__ import annotations

from dataclasses import dataclass, field
import json
import os
import pathlib
import re
import sqlite3
import tempfile
import threading
from typing import Any, Iterable, Sequence

# Theme palette (shared with PadRelay Linux GTK3 main window)
DARK_BG = "#101115"
SURFACE_BG = "#191a20"
ACCENT_COLOR = "#ff705f"

_GAME_ID_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")
_MAX_VDF_BYTES = 4 * 1024 * 1024
_MAX_VDF_DEPTH = 32
_MAX_META_BYTES = 2 * 1024 * 1024

# Steam compatibility runtimes / redistributables to filter out of game lists
_STEAM_IGNORED_APPIDS = frozenset(
    {
        "228980",   # Steamworks Common Redistributables
        "858280",   # Proton 3.7
        "961940",   # Proton 3.16
        "1054830",  # Proton 4.2
        "1070560",  # Steam Linux Runtime
        "1113280",  # Proton 4.11
        "1161040",  # Proton 5.0
        "1245040",  # Proton 5.13
        "1391110",  # Steam Linux Runtime - Soldier
        "1420170",  # Proton 6.3
        "1493710",  # Proton Experimental
        "1580130",  # Proton 7.0
        "1628350",  # Steam Linux Runtime - Sniper
        "1826330",  # Proton EasyAntiCheat Runtime
        "1887720",  # Proton 7.0
        "2180100",  # Proton Hotfix
        "2230260",  # Proton BattlEye Runtime
        "2348590",  # Proton 8.0
        "2805730",  # Proton 9.0
    }
)
_STEAM_IGNORED_NAME_RE = re.compile(
    r"^(proton\b|steam linux runtime\b|steamworks common redistributables$|slr\s*-)",
    re.IGNORECASE,
)

# Background Wine/Steam/desktop helper binaries that should not trigger matches
_IGNORED_PROC_BASENAMES = frozenset(
    {
        "wineserver",
        "services.exe",
        "winedevice.exe",
        "plugplay.exe",
        "svchost.exe",
        "rpcss.exe",
        "explorer.exe",
        "conhost.exe",
        "tabtip.exe",
        "start.exe",
        "rundll32.exe",
        "mscorsvw.exe",
        "dxdiag.exe",
        "steam.exe",
        "steam",
        "steamwebhelper",
        "steamservice.exe",
        "steamerrorreporter",
        "crashhandler.exe",
        "gameoverlayui",
        "fossilize_replay",
    }
)

# Known game wrappers/launchers whose subsequent cmdline arguments hold the game binary
_WRAPPER_PROC_BASENAMES = frozenset(
    {
        "wine",
        "wine64",
        "wine-preloader",
        "wine64-preloader",
        "proton",
        "reaper",
        "umu-run",
        "gamemoderun",
        "gamescope",
        "mangohud",
        "env",
        "sh",
        "bash",
        "dash",
        "zsh",
        "python",
        "python3",
        "bwrap",
        "srt-bwrap",
        "pressure-vessel-wrap",
        "pressure-vessel-adverb",
        "steam-launch-wrapper",
        "lutris-wrapper",
        "flatpak-spawn",
        "prime-run",
        "optirun",
        "primusrun",
        "nice",
        "ionice",
        "taskset",
        "box64",
        "box86",
        "fexinterpreter",
        "fexbash",
    }
)

_SHALLOW_SYSTEM_DIRS = frozenset(
    {
        "/",
        "/bin",
        "/sbin",
        "/usr",
        "/usr/bin",
        "/usr/local",
        "/usr/local/bin",
        "/opt",
        "/home",
        "/tmp",
        "/var",
    }
)

_GENERIC_STEMS = frozenset(
    {
        "game",
        "launch",
        "launcher",
        "start",
        "run",
        "main",
        "client",
        "play",
        "app",
        "bin",
        "bootstrap",
        "bootstrapper",
        "shipping",
    }
)
_GENERIC_DIRS = frozenset(
    {
        "bin",
        "binaries",
        "x64",
        "x86",
        "x86_64",
        "win64",
        "win32",
        "linux",
        "linux64",
        "game",
        "games",
        "release",
        "dist",
        "retail",
        "common",
        "steamapps",
        "drive_c",
        "program files",
        "program files (x86)",
    }
)

_ENV_APPID_KEYS = (
    b"SteamAppId=",
    b"SteamGameId=",
    b"STEAM_COMPAT_APP_ID=",
)

_SCOPED_DIALOG_CSS = f"""
.padrelay-game-dialog {{
    background-color: {DARK_BG};
    color: #eef0f6;
}}
.padrelay-game-dialog .padrelay-header {{
    padding: 16px 18px 12px 18px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    background-color: {DARK_BG};
}}
.padrelay-game-dialog .padrelay-search-bar {{
    padding: 12px 18px 8px 18px;
    background-color: {DARK_BG};
}}
.padrelay-game-dialog entry {{
    background-color: {SURFACE_BG};
    color: #eef0f6;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 8px;
    padding: 6px 10px;
}}
.padrelay-game-dialog entry:focus {{
    border-color: {ACCENT_COLOR};
}}
.padrelay-game-dialog .padrelay-list-frame {{
    background-color: {SURFACE_BG};
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 10px;
}}
.padrelay-game-dialog list {{
    background-color: transparent;
}}
.padrelay-game-dialog row.padrelay-game-row {{
    padding: 10px 14px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.05);
    background-color: transparent;
}}
.padrelay-game-dialog row.padrelay-game-row:hover {{
    background-color: rgba(255, 255, 255, 0.04);
}}
.padrelay-game-dialog row.padrelay-game-row:selected {{
    background-color: rgba(255, 112, 95, 0.18);
    color: #ffffff;
}}
.padrelay-game-dialog row.padrelay-section-row {{
    padding: 8px 14px 4px 14px;
    background-color: rgba(16, 17, 21, 0.55);
}}
.padrelay-game-dialog .padrelay-section-label {{
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.06em;
    color: rgba(238, 240, 246, 0.62);
}}
.padrelay-game-dialog .padrelay-game-title {{
    font-weight: 600;
    font-size: 13px;
}}
.padrelay-game-dialog .padrelay-badge {{
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    background-color: rgba(255, 255, 255, 0.08);
    color: #d6dae6;
}}
.padrelay-game-dialog .padrelay-badge-saved {{
    background-color: rgba(255, 112, 95, 0.22);
    color: {ACCENT_COLOR};
}}
.padrelay-game-dialog .padrelay-manual-card {{
    background-color: {SURFACE_BG};
    border: 1px solid rgba(255, 112, 95, 0.45);
    border-radius: 10px;
    padding: 10px 12px;
}}
.padrelay-game-dialog .padrelay-footer {{
    padding: 12px 18px 16px 18px;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    background-color: {DARK_BG};
}}
.padrelay-game-dialog button.suggested-action {{
    background-color: {ACCENT_COLOR};
    color: #101115;
    font-weight: 600;
    border-radius: 8px;
    border: none;
    padding: 6px 14px;
}}
.padrelay-game-dialog button.padrelay-remove-btn {{
    padding: 2px 8px;
    border-radius: 6px;
    font-size: 11px;
}}
"""


@dataclass(frozen=True)
class DetectedGame:
    """A locally installed game discovered from Steam, Heroic, or Lutris."""

    name: str
    source: str  # "steam", "heroic", "lutris"
    steam_appid: str = ""
    exe_path: str = ""
    install_dir: str = ""
    exe_names: tuple[str, ...] = ()
    external_id: str = ""
    subtitle: str = ""


@dataclass
class GameEntry:
    """A saved game association stored under ``GameLibrary.root``."""

    game_id: str
    name: str
    source: str = "manual"  # "steam", "heroic", "lutris", "manual"
    steam_appid: str = ""
    exe_path: str = ""
    install_dir: str = ""
    exe_names: tuple[str, ...] = field(default_factory=tuple)
    external_id: str = ""

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.game_id,
            "name": self.name,
            "source": self.source,
            "steam_appid": self.steam_appid,
            "exe_path": self.exe_path,
            "install_dir": self.install_dir,
            "exe_names": list(self.exe_names),
            "external_id": self.external_id,
        }

    @classmethod
    def from_dict(cls, game_id: str, data: dict[str, Any]) -> GameEntry | None:
        if not is_valid_game_id(game_id) or not isinstance(data, dict):
            return None
        name = _sanitize_display_name(str(data.get("name") or ""))
        if not name:
            name = game_id
        source = str(data.get("source") or "manual").strip().lower()
        if source not in {"steam", "heroic", "lutris", "manual"}:
            source = "manual"
        steam_appid = _sanitize_appid(str(data.get("steam_appid") or ""))
        exe_path = _clean_path_str(str(data.get("exe_path") or ""))
        install_dir = _clean_path_str(str(data.get("install_dir") or ""))
        raw_names = data.get("exe_names")
        exe_names_list: list[str] = []
        if isinstance(raw_names, list):
            for item in raw_names:
                if isinstance(item, str):
                    bn = _extract_basename(item)
                    if bn and bn not in exe_names_list:
                        exe_names_list.append(bn)
        if exe_path:
            bn = _extract_basename(exe_path)
            if bn and bn not in exe_names_list:
                exe_names_list.insert(0, bn)
        external_id = str(data.get("external_id") or "").strip()[:128]
        return cls(
            game_id=game_id,
            name=name,
            source=source,
            steam_appid=steam_appid,
            exe_path=exe_path,
            install_dir=install_dir,
            exe_names=tuple(exe_names_list),
            external_id=external_id,
        )


def is_valid_game_id(game_id: str) -> bool:
    """Return True if *game_id* is a safe, non-default filename identifier."""
    if not isinstance(game_id, str):
        return False
    if not game_id or game_id.lower() == "default":
        return False
    return bool(_GAME_ID_RE.fullmatch(game_id))


def _sanitize_display_name(name: str) -> str:
    cleaned = "".join(ch for ch in name if ord(ch) >= 0x20 and ord(ch) != 0x7F)
    return " ".join(cleaned.split())[:120]


def _sanitize_appid(appid: str) -> str:
    appid = appid.strip()
    if appid.isdigit() and appid != "0":
        return appid
    return ""


def _clean_path_str(path_str: str) -> str:
    s = path_str.strip()
    if not s or "\x00" in s:
        return ""
    return s


def _extract_basename(path_or_name: str) -> str:
    s = path_or_name.strip().replace("\\", "/").rstrip("/")
    if not s:
        return ""
    return s.rsplit("/", 1)[-1]


def _slugify(text: str) -> str:
    ascii_text = text.encode("ascii", "ignore").decode("ascii").lower()
    slug = re.sub(r"[^a-z0-9]+", "-", ascii_text).strip("-_")
    return slug[:48].rstrip("-_")


def make_safe_game_id(
    name: str,
    existing_ids: Iterable[str],
    *,
    steam_appid: str = "",
    exe_name: str = "",
) -> str:
    """Generate a unique, filesystem-safe game identifier (never ``default``)."""
    existing = {gid.lower() for gid in existing_ids}
    existing.add("default")

    base = _slugify(name)
    if not base or base == "default":
        clean_appid = _sanitize_appid(steam_appid)
        if clean_appid:
            base = f"steam-{clean_appid}"
    if not base or base == "default":
        if exe_name:
            stem = _strip_exe_suffixes(_extract_basename(exe_name))
            base = _slugify(stem)
    if not base or base == "default":
        base = "game"

    candidate = base
    counter = 2
    while candidate.lower() in existing or not is_valid_game_id(candidate):
        suffix = f"-{counter}"
        candidate = f"{base[: 64 - len(suffix)].rstrip('-_')}{suffix}"
        counter += 1
    return candidate


def _strip_exe_suffixes(filename: str) -> str:
    stem = filename.strip()
    for suffix in (
        ".bin.x86_64",
        ".bin.x86",
        ".x86_64",
        ".x86",
        ".appimage",
        ".exe",
        ".bin",
        ".sh",
    ):
        if stem.lower().endswith(suffix) and len(stem) > len(suffix):
            stem = stem[: -len(suffix)]
            break
    return stem


def suggest_display_name(exe_path: pathlib.Path | str) -> str:
    """Derive a clean human-readable game name from an executable path."""
    path = pathlib.Path(exe_path)
    stem = _strip_exe_suffixes(path.name)
    stem = re.sub(
        r"(?:[-_](?:win64|win32|linux|linux64|shipping|retail|release))+$",
        "",
        stem,
        flags=re.IGNORECASE,
    )
    cleaned_stem = _sanitize_display_name(re.sub(r"[._]+", " ", stem))
    if cleaned_stem and cleaned_stem.lower() not in _GENERIC_STEMS:
        return cleaned_stem

    for parent in path.parents:
        pname = _sanitize_display_name(parent.name)
        if pname and pname.lower() not in _GENERIC_DIRS and pname not in {"/", ""}:
            return pname

    return cleaned_stem or _sanitize_display_name(path.name) or "Custom Game"


# ---------------------------------------------------------------------------
# Valve KeyValues (VDF / ACF) Parser
# ---------------------------------------------------------------------------


def parse_vdf(text: str) -> dict[str, Any]:
    """Parse a Valve KeyValues (VDF/ACF) document into nested Python dicts."""
    if len(text) > _MAX_VDF_BYTES:
        return {}

    tokens: list[tuple[str, str]] = []
    n = len(text)
    i = 0
    while i < n:
        ch = text[i]
        if ch.isspace():
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            nl = text.find("\n", i + 2)
            if nl == -1:
                break
            i = nl + 1
            continue
        if ch in "{}":
            tokens.append((ch, ch))
            i += 1
            continue
        if ch == '"':
            i += 1
            buf: list[str] = []
            while i < n:
                c = text[i]
                if c == "\\" and i + 1 < n:
                    nxt = text[i + 1]
                    if nxt == "n":
                        buf.append("\n")
                    elif nxt == "t":
                        buf.append("\t")
                    elif nxt in ('"', "\\"):
                        buf.append(nxt)
                    else:
                        buf.append(nxt)
                    i += 2
                    continue
                if c == '"':
                    i += 1
                    break
                buf.append(c)
                i += 1
            tokens.append(("STR", "".join(buf)))
            continue
        # Unquoted token
        start = i
        while i < n and not text[i].isspace() and text[i] not in '{}"':
            i += 1
        tokens.append(("STR", text[start:i]))

    pos = 0
    tlen = len(tokens)

    def parse_block(depth: int) -> dict[str, Any]:
        nonlocal pos
        if depth > _MAX_VDF_DEPTH:
            return {}
        out: dict[str, Any] = {}
        while pos < tlen:
            kind, val = tokens[pos]
            if kind == "}":
                pos += 1
                break
            if kind != "STR":
                pos += 1
                continue
            key = val
            pos += 1
            if pos >= tlen:
                break
            nkind, nval = tokens[pos]
            if nkind == "{":
                pos += 1
                child = parse_block(depth + 1)
                if key in out and isinstance(out[key], dict):
                    out[key].update(child)
                else:
                    out[key] = child
            elif nkind == "STR":
                pos += 1
                out[key] = nval
            elif nkind == "}":
                break
        return out

    return parse_block(0)


def _dict_get_ci(mapping: dict[str, Any], key: str) -> Any:
    if key in mapping:
        return mapping[key]
    low = key.lower()
    for k, v in mapping.items():
        if isinstance(k, str) and k.lower() == low:
            return v
    return None


# ---------------------------------------------------------------------------
# Local Game Detectors (Steam, Heroic, Lutris)
# ---------------------------------------------------------------------------


def _default_homes() -> list[pathlib.Path]:
    homes: list[pathlib.Path] = []
    home_env = os.environ.get("HOME")
    if home_env:
        homes.append(pathlib.Path(home_env))
    else:
        try:
            homes.append(pathlib.Path.home())
        except RuntimeError:
            pass
    return homes


def _resolve_existing_dirs(candidates: Iterable[pathlib.Path]) -> list[pathlib.Path]:
    seen: set[str] = set()
    result: list[pathlib.Path] = []
    for cand in candidates:
        try:
            if not cand.is_dir():
                continue
            real = str(cand.resolve())
        except OSError:
            continue
        if real not in seen:
            seen.add(real)
            result.append(pathlib.Path(real))
    return result


def detect_steam_games(homes: Sequence[pathlib.Path] | None = None) -> list[DetectedGame]:
    """Detect locally installed Steam games from libraryfolders.vdf and appmanifests."""
    base_homes = list(homes) if homes is not None else _default_homes()
    steam_candidates: list[pathlib.Path] = []

    if homes is None:
        xdg_data = os.environ.get("XDG_DATA_HOME")
        if xdg_data:
            steam_candidates.append(pathlib.Path(xdg_data) / "Steam")

    for home in base_homes:
        steam_candidates.extend(
            [
                home / ".local" / "share" / "Steam",
                home / ".steam" / "steam",
                home / ".steam" / "debian-installation",
                home / ".var" / "app" / "com.valvesoftware.Steam" / ".local" / "share" / "Steam",
                home / "snap" / "steam" / "common" / ".local" / "share" / "Steam",
            ]
        )

    steam_roots = _resolve_existing_dirs(steam_candidates)
    library_dirs: list[pathlib.Path] = []
    seen_libs: set[str] = set()

    def add_library(lib_path: pathlib.Path) -> None:
        try:
            if not lib_path.is_dir():
                return
            real = str(lib_path.resolve())
        except OSError:
            return
        if real not in seen_libs:
            seen_libs.add(real)
            library_dirs.append(pathlib.Path(real))

    for sroot in steam_roots:
        add_library(sroot)
        for vdf_rel in ("steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"):
            vdf_path = sroot / vdf_rel
            try:
                if not vdf_path.is_file() or vdf_path.stat().st_size > _MAX_VDF_BYTES:
                    continue
                parsed = parse_vdf(vdf_path.read_text(encoding="utf-8", errors="replace"))
            except OSError:
                continue
            lf = _dict_get_ci(parsed, "libraryfolders")
            if not isinstance(lf, dict):
                continue
            for val in lf.values():
                if isinstance(val, str) and val.strip():
                    add_library(pathlib.Path(val.strip()))
                elif isinstance(val, dict):
                    p = _dict_get_ci(val, "path")
                    if isinstance(p, str) and p.strip():
                        add_library(pathlib.Path(p.strip()))

    games_by_appid: dict[str, DetectedGame] = {}
    for lib_dir in library_dirs:
        steamapps = lib_dir / "steamapps"
        if not steamapps.is_dir():
            continue
        try:
            entries = sorted(steamapps.iterdir(), key=lambda p: p.name)
        except OSError:
            continue
        for acf in entries:
            if not (acf.name.startswith("appmanifest_") and acf.name.endswith(".acf")):
                continue
            try:
                if not acf.is_file() or acf.stat().st_size > _MAX_VDF_BYTES:
                    continue
                parsed = parse_vdf(acf.read_text(encoding="utf-8", errors="replace"))
            except OSError:
                continue
            state = _dict_get_ci(parsed, "AppState")
            if not isinstance(state, dict):
                continue
            appid = _sanitize_appid(str(_dict_get_ci(state, "appid") or ""))
            if not appid or appid in _STEAM_IGNORED_APPIDS:
                continue
            name = _sanitize_display_name(str(_dict_get_ci(state, "name") or ""))
            if not name or _STEAM_IGNORED_NAME_RE.match(name):
                continue
            installdir = str(_dict_get_ci(state, "installdir") or "").strip()
            install_path = ""
            if installdir:
                cand = steamapps / "common" / installdir
                install_path = str(cand)
            if appid not in games_by_appid:
                games_by_appid[appid] = DetectedGame(
                    name=name,
                    source="steam",
                    steam_appid=appid,
                    install_dir=install_path,
                    external_id=f"steam:{appid}",
                    subtitle=f"Steam · AppID {appid}",
                )

    return sorted(games_by_appid.values(), key=lambda g: g.name.lower())


def _read_json_file(path: pathlib.Path) -> Any:
    try:
        if not path.is_file() or path.stat().st_size > _MAX_META_BYTES:
            return None
        return json.loads(path.read_text(encoding="utf-8", errors="replace"))
    except (OSError, json.JSONDecodeError, ValueError):
        return None


def detect_heroic_games(homes: Sequence[pathlib.Path] | None = None) -> list[DetectedGame]:
    """Detect locally installed games from Heroic Games Launcher metadata."""
    base_homes = list(homes) if homes is not None else _default_homes()
    heroic_candidates: list[pathlib.Path] = []
    legendary_candidates: list[pathlib.Path] = []

    if homes is None:
        xdg_cfg = os.environ.get("XDG_CONFIG_HOME")
        if xdg_cfg:
            heroic_candidates.append(pathlib.Path(xdg_cfg) / "heroic")
            legendary_candidates.append(pathlib.Path(xdg_cfg) / "legendary")

    for home in base_homes:
        heroic_candidates.extend(
            [
                home / ".config" / "heroic",
                home / ".var" / "app" / "com.heroicgameslauncher.hgl" / "config" / "heroic",
            ]
        )
        legendary_candidates.append(home / ".config" / "legendary")

    heroic_dirs = _resolve_existing_dirs(heroic_candidates)
    results: list[DetectedGame] = []
    seen_keys: set[str] = set()

    def add_game(game: DetectedGame) -> None:
        key = game.external_id or f"{game.source}:{game.name.lower()}:{game.install_dir}"
        if key not in seen_keys:
            seen_keys.add(key)
            results.append(game)

    # Legendary (Epic) installed.json
    legendary_files: list[pathlib.Path] = [
        h / "legendaryConfig" / "legendary" / "installed.json" for h in heroic_dirs
    ]
    for ldir in _resolve_existing_dirs(legendary_candidates):
        legendary_files.append(ldir / "installed.json")

    for lfile in legendary_files:
        data = _read_json_file(lfile)
        if not isinstance(data, dict):
            continue
        for app_name, info in data.items():
            if not isinstance(info, dict):
                continue
            title = _sanitize_display_name(str(info.get("title") or app_name))
            if not title:
                continue
            install_path = _clean_path_str(str(info.get("install_path") or ""))
            executable = _clean_path_str(str(info.get("executable") or ""))
            exe_path = ""
            exe_names: tuple[str, ...] = ()
            if executable:
                ep = pathlib.Path(executable)
                if not ep.is_absolute() and install_path:
                    ep = pathlib.Path(install_path) / executable
                exe_path = str(ep)
                bn = _extract_basename(exe_path)
                if bn:
                    exe_names = (bn,)
            add_game(
                DetectedGame(
                    name=title,
                    source="heroic",
                    exe_path=exe_path,
                    install_dir=install_path,
                    exe_names=exe_names,
                    external_id=f"heroic:epic:{app_name}",
                    subtitle="Heroic · Epic Games",
                )
            )

    for hdir in heroic_dirs:
        # GOG installed.json + library.json titles
        gog_titles: dict[str, str] = {}
        gog_lib = _read_json_file(hdir / "gog_store" / "library.json")
        if isinstance(gog_lib, dict) and isinstance(gog_lib.get("games"), list):
            for item in gog_lib["games"]:
                if isinstance(item, dict):
                    an = str(item.get("app_name") or item.get("appName") or "").strip()
                    tt = _sanitize_display_name(str(item.get("title") or ""))
                    if an and tt:
                        gog_titles[an] = tt

        gog_inst = _read_json_file(hdir / "gog_store" / "installed.json")
        gog_list = gog_inst.get("installed") if isinstance(gog_inst, dict) else None
        if isinstance(gog_list, list):
            for info in gog_list:
                if not isinstance(info, dict):
                    continue
                app_name = str(info.get("appName") or info.get("app_name") or "").strip()
                install_path = _clean_path_str(str(info.get("install_path") or ""))
                title = _sanitize_display_name(
                    str(info.get("title") or gog_titles.get(app_name) or "")
                )
                if not title and install_path:
                    title = _sanitize_display_name(pathlib.Path(install_path).name)
                if not title:
                    continue
                executable = _clean_path_str(str(info.get("executable") or ""))
                exe_path = ""
                exe_names = ()
                if executable:
                    ep = pathlib.Path(executable)
                    if not ep.is_absolute() and install_path:
                        ep = pathlib.Path(install_path) / executable
                    exe_path = str(ep)
                    bn = _extract_basename(exe_path)
                    if bn:
                        exe_names = (bn,)
                add_game(
                    DetectedGame(
                        name=title,
                        source="heroic",
                        exe_path=exe_path,
                        install_dir=install_path,
                        exe_names=exe_names,
                        external_id=f"heroic:gog:{app_name or title.lower()}",
                        subtitle="Heroic · GOG",
                    )
                )

        # Sideloaded Heroic apps
        sideload = _read_json_file(hdir / "sideload_apps" / "library.json")
        sl_games = sideload.get("games") if isinstance(sideload, dict) else None
        if isinstance(sl_games, list):
            for info in sl_games:
                if not isinstance(info, dict):
                    continue
                app_name = str(info.get("app_name") or "").strip()
                title = _sanitize_display_name(str(info.get("title") or ""))
                install_obj = info.get("install") if isinstance(info.get("install"), dict) else {}
                executable = _clean_path_str(str(install_obj.get("executable") or ""))
                folder = _clean_path_str(str(info.get("folder_name") or ""))
                if not title:
                    continue
                exe_names = ()
                if executable:
                    bn = _extract_basename(executable)
                    if bn:
                        exe_names = (bn,)
                add_game(
                    DetectedGame(
                        name=title,
                        source="heroic",
                        exe_path=executable,
                        install_dir=folder,
                        exe_names=exe_names,
                        external_id=f"heroic:sideload:{app_name or title.lower()}",
                        subtitle="Heroic · Sideloaded",
                    )
                )

    return sorted(results, key=lambda g: g.name.lower())


def _parse_lutris_yaml_exe(yml_path: pathlib.Path) -> tuple[str, str]:
    """Extract ``exe`` and ``working_dir`` from a Lutris game YAML without PyYAML."""
    exe = ""
    working_dir = ""
    try:
        if not yml_path.is_file() or yml_path.stat().st_size > 256 * 1024:
            return "", ""
        in_game_section = False
        for raw_line in yml_path.read_text(encoding="utf-8", errors="replace").splitlines():
            stripped = raw_line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            indent = len(raw_line) - len(raw_line.lstrip(" "))
            if indent == 0:
                in_game_section = stripped == "game:"
                continue
            if in_game_section and ":" in stripped:
                key, val = stripped.split(":", 1)
                key = key.strip()
                val = val.strip().strip("'\"")
                if key == "exe" and val and not exe:
                    exe = _clean_path_str(val)
                elif key == "working_dir" and val and not working_dir:
                    working_dir = _clean_path_str(val)
    except OSError:
        return "", ""
    return exe, working_dir


def detect_lutris_games(homes: Sequence[pathlib.Path] | None = None) -> list[DetectedGame]:
    """Detect locally installed Lutris games via read-only SQLite access to pga.db."""
    base_homes = list(homes) if homes is not None else _default_homes()
    pairs: list[tuple[pathlib.Path, pathlib.Path]] = []

    if homes is None:
        xdg_data = os.environ.get("XDG_DATA_HOME")
        xdg_cfg = os.environ.get("XDG_CONFIG_HOME")
        if xdg_data:
            if xdg_cfg:
                cfg_base = pathlib.Path(xdg_cfg) / "lutris"
            elif base_homes:
                cfg_base = base_homes[0] / ".config" / "lutris"
            else:
                cfg_base = pathlib.Path(xdg_data) / "lutris"
            pairs.append((pathlib.Path(xdg_data) / "lutris" / "pga.db", cfg_base / "games"))

    for home in base_homes:
        pairs.extend(
            [
                (home / ".local" / "share" / "lutris" / "pga.db", home / ".config" / "lutris" / "games"),
                (
                    home / ".var" / "app" / "net.lutris.Lutris" / "data" / "lutris" / "pga.db",
                    home / ".var" / "app" / "net.lutris.Lutris" / "config" / "lutris" / "games",
                ),
            ]
        )

    results: list[DetectedGame] = []
    seen_dbs: set[str] = set()
    seen_keys: set[str] = set()

    for db_path, cfg_games_dir in pairs:
        try:
            if not db_path.is_file():
                continue
            real_db = str(db_path.resolve())
        except OSError:
            continue
        if real_db in seen_dbs:
            continue
        seen_dbs.add(real_db)

        conn: sqlite3.Connection | None = None
        try:
            conn = sqlite3.connect(f"file:{real_db}?mode=ro", uri=True, timeout=0.5)
            cur = conn.cursor()
            cur.execute("PRAGMA table_info(games)")
            cols = {row[1] for row in cur.fetchall() if len(row) > 1}
            if "name" not in cols:
                continue
            want = [c for c in ("id", "name", "slug", "runner", "executable", "directory", "configpath", "installed") if c in cols]
            query = f"SELECT {', '.join(want)} FROM games"
            if "installed" in cols:
                query += " WHERE installed = 1"
            cur.execute(query)
            for row in cur.fetchall():
                rec = dict(zip(want, row))
                name = _sanitize_display_name(str(rec.get("name") or ""))
                if not name:
                    continue
                slug = str(rec.get("slug") or "").strip()
                runner = str(rec.get("runner") or "").strip()
                exe_path = _clean_path_str(str(rec.get("executable") or ""))
                install_dir = _clean_path_str(str(rec.get("directory") or ""))
                configpath = str(rec.get("configpath") or "").strip()
                if (not exe_path or not install_dir) and configpath:
                    yml = cfg_games_dir / f"{configpath}.yml"
                    y_exe, y_dir = _parse_lutris_yaml_exe(yml)
                    if not exe_path and y_exe:
                        exe_path = y_exe
                    if not install_dir and y_dir:
                        install_dir = y_dir
                # Skip Steam runner entries without exe if they're just Lutris mirrors of Steam
                if runner == "steam" and not exe_path:
                    continue
                exe_names: tuple[str, ...] = ()
                if exe_path:
                    bn = _extract_basename(exe_path)
                    if bn:
                        exe_names = (bn,)
                ext_id = f"lutris:{slug or rec.get('id') or name.lower()}"
                if ext_id in seen_keys:
                    continue
                seen_keys.add(ext_id)
                sub = f"Lutris · {runner}" if runner else "Lutris"
                results.append(
                    DetectedGame(
                        name=name,
                        source="lutris",
                        exe_path=exe_path,
                        install_dir=install_dir,
                        exe_names=exe_names,
                        external_id=ext_id,
                        subtitle=sub,
                    )
                )
        except sqlite3.Error:
            continue
        finally:
            if conn is not None:
                try:
                    conn.close()
                except sqlite3.Error:
                    pass

    return sorted(results, key=lambda g: g.name.lower())


def detect_installed_games(homes: Sequence[pathlib.Path] | None = None) -> list[DetectedGame]:
    """Detect locally installed games across Steam, Heroic, and Lutris."""
    games: list[DetectedGame] = []
    games.extend(detect_steam_games(homes))
    games.extend(detect_heroic_games(homes))
    games.extend(detect_lutris_games(homes))
    games.sort(key=lambda g: (g.name.lower(), g.source))
    return games


# ---------------------------------------------------------------------------
# /proc Path Normalization & Matching Helpers (No GTK)
# ---------------------------------------------------------------------------


def _normalize_fs_path(raw: str) -> str:
    """Normalize a Linux or Wine/Proton path for matching."""
    s = raw.strip().strip('"').strip("'")
    if not s:
        return ""
    # Handle Wine Z:\path\to\game.exe -> /path/to/game.exe
    if len(s) >= 3 and s[1] == ":" and s[2] in ("\\", "/"):
        drive = s[0].lower()
        rest = s[2:].replace("\\", "/")
        if drive == "z":
            s = rest
        else:
            s = f"{drive}:{rest}"
    else:
        s = s.replace("\\", "/")
    while "//" in s:
        s = s.replace("//", "/")
    if len(s) > 1 and s.endswith("/"):
        s = s[:-1]
    return s


def _normalize_exe_key(path_str: str) -> str:
    norm = _normalize_fs_path(path_str)
    if not norm:
        return ""
    if norm.lower().endswith(".exe") or (len(norm) >= 2 and norm[1] == ":"):
        return norm.lower()
    return norm


def _drive_c_suffix(path_str: str) -> str:
    """Extract normalized ``drive_c/...`` suffix for Wine prefix matching."""
    norm = _normalize_fs_path(path_str).lower()
    if norm.startswith("c:/"):
        return "drive_c/" + norm[3:]
    idx = norm.find("/drive_c/")
    if idx != -1:
        return norm[idx + 1 :]
    return ""


def _split_wine_exe_token(token: str) -> list[str]:
    """Split a cmdline token, handling Wine's occasional ``game.exe -args`` argv[0]."""
    out = [token]
    low = token.lower()
    idx = low.find(".exe ")
    if idx != -1:
        out.append(token[: idx + 4])
    return out


def _extract_appid_from_environ(raw_env: bytes) -> str:
    """Fast bytes-level extraction of Steam AppID from /proc/<pid>/environ."""
    for key in _ENV_APPID_KEYS:
        start = 0
        while True:
            idx = raw_env.find(key, start)
            if idx == -1:
                break
            if idx == 0 or raw_env[idx - 1] == 0:
                val_start = idx + len(key)
                end = raw_env.find(b"\x00", val_start)
                raw_val = raw_env[val_start:] if end == -1 else raw_env[val_start:end]
                if raw_val and raw_val != b"0" and raw_val.isdigit():
                    return raw_val.decode("ascii")
            start = idx + len(key)
    return ""


def _extract_reaper_appid(args: list[str]) -> str:
    """Extract Steam AppID from ``reaper SteamLaunch AppId=<id>`` cmdline."""
    for tok in args:
        if tok.startswith("AppId="):
            val = _sanitize_appid(tok[6:])
            if val:
                return val
    return ""


# ---------------------------------------------------------------------------
# GameLibrary API
# ---------------------------------------------------------------------------


class GameLibrary:
    """Persistent per-game profile metadata store, chooser, and /proc matcher.

    Args:
        root: Directory where metadata (``games.json``) and game ``.conf``
            profiles (under ``root/games/``) are stored.
        proc_root: Optional override for ``/proc`` (for isolated testing).
        search_homes: Optional override for home directories scanned during
            local game detection (for isolated testing).
    """

    def __init__(
        self,
        root: pathlib.Path,
        *,
        proc_root: pathlib.Path | None = None,
        search_homes: Sequence[pathlib.Path] | None = None,
    ) -> None:
        self._root = pathlib.Path(root)
        self._meta_path = self._root / "games.json"
        self._profiles_dir = self._root / "games"
        self._proc_root = pathlib.Path(proc_root) if proc_root is not None else pathlib.Path("/proc")
        self._search_homes = tuple(pathlib.Path(h) for h in search_homes) if search_homes is not None else None

        self._lock = threading.RLock()
        self._entries: dict[str, GameEntry] = {}
        self._meta_sig: tuple[int, int] | None = None  # (mtime_ns, size)

        # Precomputed immutable indices for fast /proc matching
        self._appid_index: dict[str, str] = {}
        self._exe_path_index: dict[str, str] = {}
        self._drive_c_index: dict[str, str] = {}
        self._exe_name_index: dict[str, str] = {}
        self._install_dir_index: tuple[tuple[str, str], ...] = ()

        self._load_locked(force=True)

    @property
    def root(self) -> pathlib.Path:
        return self._root

    # -- Public API ----------------------------------------------------------

    def profiles(self) -> dict[str, str]:
        """Return ``{game_id: display_name}`` for all saved games (excluding ``default``)."""
        with self._lock:
            self._refresh_if_changed_locked()
            ordered = sorted(self._entries.values(), key=lambda e: (e.name.lower(), e.game_id))
            return {e.game_id: e.name for e in ordered if e.game_id.lower() != "default"}

    def path(self, game_id: str) -> pathlib.Path:
        """Return the safe ``.conf`` profile path for *game_id* under ``root``."""
        if not is_valid_game_id(game_id):
            raise ValueError(f"Invalid game_id: {game_id!r}")
        target = self._profiles_dir / f"{game_id}.conf"
        # Defense-in-depth path containment check
        base_resolved = self._profiles_dir.resolve()
        target_resolved = target.resolve()
        if target_resolved.parent != base_resolved:
            raise ValueError(f"Game profile path escapes library root: {game_id!r}")
        return target

    def choose(self, parent: Any) -> str | None:
        """Open the native GTK3 modal game chooser and return a safe unique game ID or None."""
        gtk, gdk, pango = _require_gtk()
        dialog = _GameChooserDialog(self, parent, gtk, gdk, pango)
        try:
            return dialog.run_chooser()
        finally:
            dialog.destroy()

    def running(self, foreground: int | None = None) -> str:
        """Return the ``game_id`` of the currently running associated game, or ``''``.

        Designed to be called at ~2s intervals from a worker thread while active.
        Does not touch GTK or GLib.
        """
        with self._lock:
            self._refresh_if_changed_locked()
            if not self._entries:
                return ""
            appid_idx = self._appid_index
            exe_path_idx = self._exe_path_index
            drive_c_idx = self._drive_c_index
            exe_name_idx = self._exe_name_index
            install_dirs = self._install_dir_index

        return self._scan_proc(
            foreground=foreground,
            appid_idx=appid_idx,
            exe_path_idx=exe_path_idx,
            drive_c_idx=drive_c_idx,
            exe_name_idx=exe_name_idx,
            install_dirs=install_dirs,
        )

    # -- Additional helpers (used by dialog & tests) -------------------------

    def entries(self) -> dict[str, GameEntry]:
        """Return a snapshot copy of all saved ``GameEntry`` objects."""
        with self._lock:
            self._refresh_if_changed_locked()
            return dict(self._entries)

    def detect_installed(self) -> list[DetectedGame]:
        """Detect locally installed Steam, Heroic, and Lutris games (never launches anything)."""
        return detect_installed_games(self._search_homes)

    def register_game(
        self,
        name: str,
        *,
        source: str = "manual",
        steam_appid: str = "",
        exe_path: str = "",
        install_dir: str = "",
        exe_names: Sequence[str] = (),
        external_id: str = "",
    ) -> str:
        """Register a new game association or return the existing matching ``game_id``."""
        clean_name = _sanitize_display_name(name)
        clean_appid = _sanitize_appid(steam_appid)
        clean_exe = _clean_path_str(exe_path)
        clean_dir = _clean_path_str(install_dir)
        clean_src = source.strip().lower()
        if clean_src not in {"steam", "heroic", "lutris", "manual"}:
            clean_src = "manual"

        names_list: list[str] = []
        if clean_exe:
            bn = _extract_basename(clean_exe)
            if bn:
                names_list.append(bn)
        for item in exe_names:
            bn = _extract_basename(item)
            if bn and bn not in names_list:
                names_list.append(bn)

        if not clean_name:
            if clean_exe:
                clean_name = suggest_display_name(clean_exe)
            elif clean_appid:
                clean_name = f"Steam App {clean_appid}"
            else:
                clean_name = "Custom Game"

        with self._lock:
            self._refresh_if_changed_locked()
            existing_id = self._find_existing_locked(
                steam_appid=clean_appid,
                exe_path=clean_exe,
                external_id=external_id,
                install_dir=clean_dir if clean_src != "manual" else "",
            )
            if existing_id is not None:
                prev = self._entries[existing_id]
                merged_names = list(prev.exe_names)
                for bn in names_list:
                    if bn not in merged_names:
                        merged_names.append(bn)
                updated = GameEntry(
                    game_id=existing_id,
                    name=prev.name or clean_name,
                    source=prev.source,
                    steam_appid=prev.steam_appid or clean_appid,
                    exe_path=prev.exe_path or clean_exe,
                    install_dir=prev.install_dir or clean_dir,
                    exe_names=tuple(merged_names),
                    external_id=prev.external_id or external_id,
                )
                if updated != prev:
                    self._entries[existing_id] = updated
                    self._save_locked()
                else:
                    self._profiles_dir.mkdir(parents=True, exist_ok=True)
                return existing_id

            new_id = make_safe_game_id(
                clean_name,
                self._entries.keys(),
                steam_appid=clean_appid,
                exe_name=names_list[0] if names_list else "",
            )
            self._entries[new_id] = GameEntry(
                game_id=new_id,
                name=clean_name,
                source=clean_src,
                steam_appid=clean_appid,
                exe_path=clean_exe,
                install_dir=clean_dir,
                exe_names=tuple(names_list),
                external_id=external_id.strip()[:128],
            )
            self._save_locked()
            return new_id

    def remove(self, game_id: str) -> bool:
        """Remove a saved game association from metadata (leaves user .conf untouched)."""
        with self._lock:
            self._refresh_if_changed_locked()
            if game_id not in self._entries:
                return False
            del self._entries[game_id]
            self._save_locked()
            return True

    # -- Internal storage & indexing -----------------------------------------

    def _find_existing_locked(
        self,
        *,
        steam_appid: str,
        exe_path: str,
        external_id: str,
        install_dir: str,
    ) -> str | None:
        norm_exe = _normalize_exe_key(exe_path) if exe_path else ""
        norm_dir = _normalize_fs_path(install_dir) if install_dir else ""
        for gid, entry in self._entries.items():
            if steam_appid and entry.steam_appid == steam_appid:
                return gid
            if external_id and entry.external_id == external_id:
                return gid
            if norm_exe and entry.exe_path and _normalize_exe_key(entry.exe_path) == norm_exe:
                return gid
            if norm_dir and entry.install_dir and _normalize_fs_path(entry.install_dir) == norm_dir:
                return gid
        return None

    def _refresh_if_changed_locked(self) -> None:
        try:
            st = self._meta_path.stat()
            sig = (st.st_mtime_ns, st.st_size)
        except OSError:
            if self._meta_sig is not None:
                self._entries.clear()
                self._meta_sig = None
                self._rebuild_indices_locked()
            return
        if sig != self._meta_sig:
            self._load_locked(force=True)

    def _load_locked(self, *, force: bool = False) -> None:
        try:
            st = self._meta_path.stat()
        except OSError:
            self._entries.clear()
            self._meta_sig = None
            self._rebuild_indices_locked()
            return
        sig = (st.st_mtime_ns, st.st_size)
        if not force and sig == self._meta_sig:
            return
        if st.st_size > _MAX_META_BYTES:
            return
        try:
            raw = json.loads(self._meta_path.read_text(encoding="utf-8", errors="replace"))
        except (OSError, json.JSONDecodeError, ValueError):
            self._entries.clear()
            self._meta_sig = sig
            self._rebuild_indices_locked()
            return

        loaded: dict[str, GameEntry] = {}
        games_obj = raw.get("games") if isinstance(raw, dict) else None
        if isinstance(games_obj, dict):
            for gid, item in games_obj.items():
                entry = GameEntry.from_dict(str(gid), item)
                if entry is not None:
                    loaded[entry.game_id] = entry

        self._entries = loaded
        self._meta_sig = sig
        self._rebuild_indices_locked()

    def _save_locked(self) -> None:
        self._root.mkdir(parents=True, exist_ok=True)
        self._profiles_dir.mkdir(parents=True, exist_ok=True)
        payload = {
            "version": 1,
            "games": {gid: entry.to_dict() for gid, entry in sorted(self._entries.items())},
        }
        encoded = json.dumps(payload, indent=2, sort_keys=True) + "\n"
        tmp_path: str | None = None
        try:
            fd, tmp_path = tempfile.mkstemp(prefix=".games-", suffix=".tmp", dir=str(self._root))
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                fh.write(encoded)
                fh.flush()
                os.fsync(fh.fileno())
            os.replace(tmp_path, self._meta_path)
            tmp_path = None
            st = self._meta_path.stat()
            self._meta_sig = (st.st_mtime_ns, st.st_size)
        finally:
            if tmp_path is not None:
                try:
                    os.unlink(tmp_path)
                except OSError:
                    pass
        self._rebuild_indices_locked()

    def _rebuild_indices_locked(self) -> None:
        appid_idx: dict[str, str] = {}
        exe_path_idx: dict[str, str] = {}
        drive_c_idx: dict[str, str] = {}
        exe_name_idx: dict[str, str] = {}
        install_dirs: list[tuple[str, str]] = []

        for gid, entry in sorted(self._entries.items()):
            if entry.steam_appid:
                appid_idx.setdefault(entry.steam_appid, gid)
            if entry.exe_path:
                ek = _normalize_exe_key(entry.exe_path)
                if ek:
                    exe_path_idx.setdefault(ek, gid)
                try:
                    resolved = str(pathlib.Path(entry.exe_path).resolve())
                    rk = _normalize_exe_key(resolved)
                    if rk:
                        exe_path_idx.setdefault(rk, gid)
                except OSError:
                    pass
                dc = _drive_c_suffix(entry.exe_path)
                if dc:
                    drive_c_idx.setdefault(dc, gid)
            for bn in entry.exe_names:
                key = bn.lower() if bn.lower().endswith(".exe") else bn
                if key and key.lower() not in _IGNORED_PROC_BASENAMES:
                    exe_name_idx.setdefault(key, gid)
            if entry.install_dir and entry.source != "manual":
                nd = _normalize_fs_path(entry.install_dir)
                if nd and nd.lower() not in _SHALLOW_SYSTEM_DIRS and len(pathlib.PurePosixPath(nd).parts) >= 3:
                    install_dirs.append((nd.lower(), gid))
                    try:
                        rd = _normalize_fs_path(str(pathlib.Path(entry.install_dir).resolve()))
                        if (
                            rd
                            and rd.lower() not in _SHALLOW_SYSTEM_DIRS
                            and len(pathlib.PurePosixPath(rd).parts) >= 3
                            and rd.lower() != nd.lower()
                        ):
                            install_dirs.append((rd.lower(), gid))
                    except OSError:
                        pass

        # Longest install_dir first so nested directories win over parent dirs
        install_dirs.sort(key=lambda pair: len(pair[0]), reverse=True)
        self._appid_index = appid_idx
        self._exe_path_index = exe_path_idx
        self._drive_c_index = drive_c_idx
        self._exe_name_index = exe_name_idx
        self._install_dir_index = tuple(install_dirs)

    # -- /proc Scanner -------------------------------------------------------

    def _scan_proc(
        self,
        *,
        foreground: int | None = None,
        appid_idx: dict[str, str],
        exe_path_idx: dict[str, str],
        drive_c_idx: dict[str, str],
        exe_name_idx: dict[str, str],
        install_dirs: tuple[tuple[str, str], ...],
    ) -> str:
        my_pid = str(os.getpid())
        my_uid = os.getuid() if hasattr(os, "getuid") else -1
        need_environ = bool(appid_idx)
        need_exe_checks = bool(exe_path_idx or drive_c_idx or exe_name_idx or install_dirs)

        best_prio = 99
        best_gid = ""

        try:
            it = os.scandir(self._proc_root)
        except OSError:
            return ""

        with it:
            for dirent in it:
                pid_name = dirent.name
                if foreground and pid_name != str(foreground):
                    continue
                if not pid_name.isdigit() or pid_name == my_pid:
                    continue
                if my_uid >= 0:
                    try:
                        if dirent.stat(follow_symlinks=False).st_uid != my_uid:
                            continue
                    except OSError:
                        continue

                pdir = dirent.path
                # Read cmdline first: empty for kernel threads, tiny single read
                try:
                    with open(os.path.join(pdir, "cmdline"), "rb") as fh:
                        raw_cmd = fh.read(16384)
                except OSError:
                    continue
                if not raw_cmd:
                    continue

                args = [
                    part.decode("utf-8", errors="surrogateescape")
                    for part in raw_cmd.split(b"\x00")
                    if part
                ]
                if not args:
                    continue

                first_tok = _split_wine_exe_token(args[0])[-1]
                first_bn = _extract_basename(first_tok).lower()
                if first_bn in _IGNORED_PROC_BASENAMES:
                    continue

                # Priority 1: Steam AppID via reaper cmdline or /proc/<pid>/environ
                if need_environ:
                    reaper_appid = _extract_reaper_appid(args) if first_bn == "reaper" else ""
                    if reaper_appid and reaper_appid in appid_idx:
                        return appid_idx[reaper_appid]
                    try:
                        with open(os.path.join(pdir, "environ"), "rb") as fh:
                            raw_env = fh.read(65536)
                        env_appid = _extract_appid_from_environ(raw_env)
                        if env_appid and env_appid in appid_idx:
                            return appid_idx[env_appid]
                    except OSError:
                        pass

                if not need_exe_checks or best_prio <= 2:
                    continue

                # Check /proc/<pid>/exe symlink
                exe_link = ""
                try:
                    exe_link = os.readlink(os.path.join(pdir, "exe"))
                    if exe_link.endswith(" (deleted)"):
                        exe_link = exe_link[:-10]
                except OSError:
                    pass

                # Gather candidate executable paths/tokens (exe link + argv[0], plus args for wrappers)
                candidates: list[str] = []
                if exe_link:
                    candidates.append(exe_link)
                candidates.extend(_split_wine_exe_token(args[0]))
                exe_bn = _extract_basename(exe_link).lower() if exe_link else ""
                is_wrapper = (
                    first_bn in _WRAPPER_PROC_BASENAMES
                    or exe_bn in _WRAPPER_PROC_BASENAMES
                    or first_bn.startswith("python3.")
                    or exe_bn.startswith("python3.")
                )
                if is_wrapper:
                    for tok in args[1:]:
                        if tok.startswith("-"):
                            continue
                        candidates.extend(_split_wine_exe_token(tok))

                # Priority 2: Exact normalized exe_path (or Wine drive_c suffix)
                if exe_path_idx or drive_c_idx:
                    for cand in candidates:
                        ek = _normalize_exe_key(cand)
                        if ek in exe_path_idx:
                            best_prio = 2
                            best_gid = exe_path_idx[ek]
                            if not need_environ:
                                return best_gid
                            break
                        if drive_c_idx:
                            dc = _drive_c_suffix(cand)
                            if dc and dc in drive_c_idx:
                                best_prio = 2
                                best_gid = drive_c_idx[dc]
                                if not need_environ:
                                    return best_gid
                                break
                    if best_prio <= 2:
                        continue

                # Priority 3: Basename match (cmdline / exe / comm)
                if exe_name_idx and best_prio > 3:
                    for cand in candidates:
                        bn = _extract_basename(cand)
                        if not bn:
                            continue
                        key = bn.lower() if bn.lower().endswith(".exe") else bn
                        if key in exe_name_idx:
                            best_prio = 3
                            best_gid = exe_name_idx[key]
                            break
                    if best_prio > 3:
                        try:
                            with open(os.path.join(pdir, "comm"), "r", encoding="utf-8", errors="replace") as fh:
                                comm = fh.read(64).strip()
                            if comm:
                                ckey = comm.lower() if comm.lower().endswith(".exe") else comm
                                if ckey in exe_name_idx and len(ckey) <= 15:
                                    best_prio = 3
                                    best_gid = exe_name_idx[ckey]
                        except OSError:
                            pass

                # Priority 4: Install directory boundary match
                if install_dirs and best_prio > 4:
                    for cand in candidates:
                        nc = _normalize_fs_path(cand).lower()
                        if not nc:
                            continue
                        for ndir, gid in install_dirs:
                            if nc == ndir or nc.startswith(ndir + "/"):
                                best_prio = 4
                                best_gid = gid
                                break
                        if best_prio <= 4:
                            break

        return best_gid


# ---------------------------------------------------------------------------
# GTK3 Native Modal Game Chooser (Lazy-imported)
# ---------------------------------------------------------------------------

_GTK_CSS_APPLIED = False


def _require_gtk() -> tuple[Any, Any, Any]:
    import gi

    gi.require_version("Gtk", "3.0")
    gi.require_version("Gdk", "3.0")
    from gi.repository import Gdk, Gtk, Pango

    return Gtk, Gdk, Pango


def _ensure_dialog_css(gtk: Any, gdk: Any) -> None:
    global _GTK_CSS_APPLIED
    if _GTK_CSS_APPLIED:
        return
    screen = gdk.Screen.get_default()
    if screen is None:
        return
    provider = gtk.CssProvider()
    provider.load_from_data(_SCOPED_DIALOG_CSS.encode("utf-8"))
    # Priority 500: above GTK theme (200), below main's global PRIORITY_APPLICATION (600)
    gtk.StyleContext.add_provider_for_screen(screen, provider, 500)
    _GTK_CSS_APPLIED = True


class _GameChooserDialog:
    """Polished native GTK3 modal chooser for saved, detected, and manual games."""

    def __init__(self, library: GameLibrary, parent: Any, gtk: Any, gdk: Any, pango: Any) -> None:
        self._lib = library
        self._gtk = gtk
        self._gdk = gdk
        self._pango = pango
        self._selected_game_id: str | None = None
        self._manual_exe_path: str = ""
        self._detected: list[DetectedGame] = []

        _ensure_dialog_css(gtk, gdk)

        self.dialog = gtk.Dialog(
            title="Choose Game Profile",
            transient_for=parent,
            modal=True,
            destroy_with_parent=True,
        )
        self.dialog.set_default_size(580, 560)
        self.dialog.set_size_request(460, 420)
        self.dialog.get_style_context().add_class("padrelay-game-dialog")

        content = self.dialog.get_content_area()
        content.set_spacing(0)
        content.set_border_width(0)

        # Header
        header_box = gtk.Box(orientation=gtk.Orientation.VERTICAL, spacing=4)
        header_box.get_style_context().add_class("padrelay-header")
        title_lbl = gtk.Label(label="Choose Game")
        title_lbl.set_xalign(0.0)
        title_lbl.get_style_context().add_class("title")
        subtitle_lbl = gtk.Label(
            label="Pick a saved or detected game, or browse for an executable. PadRelay never launches games."
        )
        subtitle_lbl.set_xalign(0.0)
        subtitle_lbl.set_line_wrap(True)
        subtitle_lbl.get_style_context().add_class("dim-label")
        subtitle_lbl.get_style_context().add_class("small")
        header_box.pack_start(title_lbl, False, False, 0)
        header_box.pack_start(subtitle_lbl, False, False, 0)
        content.pack_start(header_box, False, False, 0)

        # Search bar
        search_box = gtk.Box(orientation=gtk.Orientation.HORIZONTAL, spacing=8)
        search_box.get_style_context().add_class("padrelay-search-bar")
        self.search_entry = gtk.SearchEntry()
        self.search_entry.set_placeholder_text("Search by title, Steam AppID, or executable...")
        self.search_entry.connect("changed", self._on_search_changed)
        self.search_entry.connect("activate", self._on_activate_default)
        search_box.pack_start(self.search_entry, True, True, 0)
        content.pack_start(search_box, False, False, 0)

        # Main scrollable game list
        list_margin = gtk.Box(orientation=gtk.Orientation.VERTICAL, spacing=10)
        list_margin.set_margin_start(18)
        list_margin.set_margin_end(18)
        list_margin.set_margin_top(6)
        list_margin.set_margin_bottom(10)

        list_frame = gtk.Frame()
        list_frame.set_shadow_type(gtk.ShadowType.NONE)
        list_frame.get_style_context().add_class("padrelay-list-frame")

        scrolled = gtk.ScrolledWindow()
        scrolled.set_policy(gtk.PolicyType.NEVER, gtk.PolicyType.AUTOMATIC)
        scrolled.set_vexpand(True)

        self.listbox = gtk.ListBox()
        self.listbox.set_selection_mode(gtk.SelectionMode.SINGLE)
        self.listbox.set_activate_on_single_click(False)
        self.listbox.connect("row-selected", self._on_row_selected)
        self.listbox.connect("row-activated", self._on_row_activated)

        self._empty_label = gtk.Label(
            label="No matching games found.\nUse \"Browse Executable...\" below to associate any game."
        )
        self._empty_label.set_justify(gtk.Justification.CENTER)
        self._empty_label.set_margin_top(32)
        self._empty_label.set_margin_bottom(32)
        self._empty_label.get_style_context().add_class("dim-label")
        self._empty_label.show()
        self.listbox.set_placeholder(self._empty_label)

        scrolled.add(self.listbox)
        list_frame.add(scrolled)
        list_margin.pack_start(list_frame, True, True, 0)

        # Inline manual executable confirmation card (hidden until user picks a file)
        self.manual_card = gtk.Box(orientation=gtk.Orientation.VERTICAL, spacing=6)
        self.manual_card.get_style_context().add_class("padrelay-manual-card")
        manual_top = gtk.Box(orientation=gtk.Orientation.HORIZONTAL, spacing=8)
        manual_hdr = gtk.Label(label="Manual Executable Association")
        manual_hdr.set_xalign(0.0)
        manual_hdr.get_style_context().add_class("padrelay-game-title")
        clear_btn = gtk.Button(label="Clear")
        clear_btn.set_relief(gtk.ReliefStyle.NONE)
        clear_btn.get_style_context().add_class("flat")
        clear_btn.connect("clicked", self._on_clear_manual)
        manual_top.pack_start(manual_hdr, True, True, 0)
        manual_top.pack_end(clear_btn, False, False, 0)

        self.manual_name_entry = gtk.Entry()
        self.manual_name_entry.set_placeholder_text("Game display name")
        self.manual_name_entry.connect("changed", lambda _e: self._update_select_sensitivity())
        self.manual_name_entry.connect("activate", self._on_activate_default)

        self.manual_path_label = gtk.Label(label="")
        self.manual_path_label.set_xalign(0.0)
        self.manual_path_label.set_ellipsize(self._pango.EllipsizeMode.END)
        self.manual_path_label.get_style_context().add_class("dim-label")
        self.manual_path_label.get_style_context().add_class("small")

        self.manual_card.pack_start(manual_top, False, False, 0)
        self.manual_card.pack_start(self.manual_name_entry, False, False, 0)
        self.manual_card.pack_start(self.manual_path_label, False, False, 0)
        list_margin.pack_start(self.manual_card, False, False, 0)

        content.pack_start(list_margin, True, True, 0)

        # Footer action bar
        footer = gtk.Box(orientation=gtk.Orientation.HORIZONTAL, spacing=8)
        footer.get_style_context().add_class("padrelay-footer")

        self.browse_btn = gtk.Button(label="Browse Executable...")
        self.browse_btn.connect("clicked", self._on_browse_clicked)
        footer.pack_start(self.browse_btn, False, False, 0)

        self.cancel_btn = gtk.Button(label="Cancel")
        self.cancel_btn.connect("clicked", lambda _b: self.dialog.response(gtk.ResponseType.CANCEL))

        self.select_btn = gtk.Button(label="Select Game")
        self.select_btn.get_style_context().add_class("suggested-action")
        self.select_btn.set_sensitive(False)
        self.select_btn.connect("clicked", self._on_confirm_clicked)

        footer.pack_end(self.select_btn, False, False, 0)
        footer.pack_end(self.cancel_btn, False, False, 0)
        content.pack_end(footer, False, False, 0)

        self.dialog.show_all()
        self.manual_card.hide()

        self._detected = self._lib.detect_installed()
        self._populate_rows()

    def run_chooser(self) -> str | None:
        resp = self.dialog.run()
        if resp == self._gtk.ResponseType.OK:
            return self._selected_game_id
        return None

    def destroy(self) -> None:
        self.dialog.destroy()

    # -- Row Building & Filtering --------------------------------------------

    def _populate_rows(self) -> None:
        for child in list(self.listbox.get_children()):
            self.listbox.remove(child)

        query = self.search_entry.get_text().strip().lower()
        saved_entries = sorted(
            self._lib.entries().values(),
            key=lambda e: (e.name.lower(), e.game_id),
        )

        # Track saved identifiers so detected list does not duplicate saved games
        saved_appids = {e.steam_appid for e in saved_entries if e.steam_appid}
        saved_ext_ids = {e.external_id for e in saved_entries if e.external_id}
        saved_exes = {_normalize_exe_key(e.exe_path) for e in saved_entries if e.exe_path}
        saved_dirs = {_normalize_fs_path(e.install_dir) for e in saved_entries if e.install_dir}

        filtered_saved = [e for e in saved_entries if self._matches_saved(e, query)]
        filtered_detected = [
            g
            for g in self._detected
            if not self._is_already_saved(g, saved_appids, saved_ext_ids, saved_exes, saved_dirs)
            and self._matches_detected(g, query)
        ]

        if filtered_saved:
            self._add_section_header(f"SAVED GAMES ({len(filtered_saved)})")
            for entry in filtered_saved:
                self._add_saved_row(entry)

        if filtered_detected:
            self._add_section_header(f"DETECTED GAMES ({len(filtered_detected)})")
            for game in filtered_detected:
                self._add_detected_row(game)

        self.listbox.show_all()
        self._update_select_sensitivity()

    def _is_already_saved(
        self,
        game: DetectedGame,
        saved_appids: set[str],
        saved_ext_ids: set[str],
        saved_exes: set[str],
        saved_dirs: set[str],
    ) -> bool:
        if game.steam_appid and game.steam_appid in saved_appids:
            return True
        if game.external_id and game.external_id in saved_ext_ids:
            return True
        if game.exe_path and _normalize_exe_key(game.exe_path) in saved_exes:
            return True
        if game.install_dir and _normalize_fs_path(game.install_dir) in saved_dirs:
            return True
        return False

    def _matches_saved(self, entry: GameEntry, query: str) -> bool:
        if not query:
            return True
        hay = " ".join(
            [
                entry.name,
                entry.game_id,
                entry.source,
                entry.steam_appid,
                entry.exe_path,
                entry.install_dir,
                " ".join(entry.exe_names),
            ]
        ).lower()
        return query in hay

    def _matches_detected(self, game: DetectedGame, query: str) -> bool:
        if not query:
            return True
        hay = " ".join(
            [
                game.name,
                game.source,
                game.steam_appid,
                game.exe_path,
                game.install_dir,
                game.subtitle,
                " ".join(game.exe_names),
            ]
        ).lower()
        return query in hay

    def _add_section_header(self, text: str) -> None:
        row = self._gtk.ListBoxRow()
        row.set_selectable(False)
        row.set_activatable(False)
        row.get_style_context().add_class("padrelay-section-row")
        lbl = self._gtk.Label(label=text)
        lbl.set_xalign(0.0)
        lbl.get_style_context().add_class("padrelay-section-label")
        row.add(lbl)
        self.listbox.add(row)

    def _add_saved_row(self, entry: GameEntry) -> None:
        row = self._gtk.ListBoxRow()
        row.get_style_context().add_class("padrelay-game-row")
        row._padrelay_kind = "saved"  # type: ignore[attr-defined]
        row._padrelay_data = entry  # type: ignore[attr-defined]

        hbox = self._gtk.Box(orientation=self._gtk.Orientation.HORIZONTAL, spacing=10)
        vbox = self._gtk.Box(orientation=self._gtk.Orientation.VERTICAL, spacing=2)

        title = self._gtk.Label(label=entry.name)
        title.set_xalign(0.0)
        title.set_ellipsize(self._pango.EllipsizeMode.END)
        title.get_style_context().add_class("padrelay-game-title")

        sub_parts: list[str] = []
        if entry.steam_appid:
            sub_parts.append(f"Steam · AppID {entry.steam_appid}")
        elif entry.source in {"heroic", "lutris"}:
            sub_parts.append(entry.source.capitalize())
        if entry.exe_names:
            sub_parts.append(entry.exe_names[0])
        elif entry.exe_path:
            sub_parts.append(_extract_basename(entry.exe_path))
        sub_text = " · ".join(sub_parts) if sub_parts else f"ID: {entry.game_id}"

        subtitle = self._gtk.Label(label=sub_text)
        subtitle.set_xalign(0.0)
        subtitle.set_ellipsize(self._pango.EllipsizeMode.END)
        subtitle.get_style_context().add_class("dim-label")
        subtitle.get_style_context().add_class("small")

        vbox.pack_start(title, False, False, 0)
        vbox.pack_start(subtitle, False, False, 0)
        hbox.pack_start(vbox, True, True, 0)

        badge = self._gtk.Label(label="Saved")
        badge.set_valign(self._gtk.Align.CENTER)
        badge.get_style_context().add_class("padrelay-badge")
        badge.get_style_context().add_class("padrelay-badge-saved")
        badge.get_style_context().add_class("accent")
        hbox.pack_start(badge, False, False, 0)

        remove_btn = self._gtk.Button(label="Remove")
        remove_btn.set_valign(self._gtk.Align.CENTER)
        remove_btn.set_relief(self._gtk.ReliefStyle.NONE)
        remove_btn.set_tooltip_text("Remove saved game association")
        remove_btn.get_style_context().add_class("flat")
        remove_btn.get_style_context().add_class("padrelay-remove-btn")
        remove_btn.connect("clicked", self._on_remove_saved, entry.game_id)
        hbox.pack_start(remove_btn, False, False, 0)

        row.add(hbox)
        self.listbox.add(row)

    def _add_detected_row(self, game: DetectedGame) -> None:
        row = self._gtk.ListBoxRow()
        row.get_style_context().add_class("padrelay-game-row")
        row._padrelay_kind = "detected"  # type: ignore[attr-defined]
        row._padrelay_data = game  # type: ignore[attr-defined]

        hbox = self._gtk.Box(orientation=self._gtk.Orientation.HORIZONTAL, spacing=10)
        vbox = self._gtk.Box(orientation=self._gtk.Orientation.VERTICAL, spacing=2)

        title = self._gtk.Label(label=game.name)
        title.set_xalign(0.0)
        title.set_ellipsize(self._pango.EllipsizeMode.END)
        title.get_style_context().add_class("padrelay-game-title")

        sub_text = game.subtitle or game.source.capitalize()
        if game.exe_names and game.exe_names[0] not in sub_text:
            sub_text = f"{sub_text} · {game.exe_names[0]}"
        subtitle = self._gtk.Label(label=sub_text)
        subtitle.set_xalign(0.0)
        subtitle.set_ellipsize(self._pango.EllipsizeMode.END)
        subtitle.get_style_context().add_class("dim-label")
        subtitle.get_style_context().add_class("small")

        vbox.pack_start(title, False, False, 0)
        vbox.pack_start(subtitle, False, False, 0)
        hbox.pack_start(vbox, True, True, 0)

        badge = self._gtk.Label(label=game.source.capitalize())
        badge.set_valign(self._gtk.Align.CENTER)
        badge.get_style_context().add_class("padrelay-badge")
        hbox.pack_start(badge, False, False, 0)

        row.add(hbox)
        self.listbox.add(row)

    # -- Interactions --------------------------------------------------------

    def _on_search_changed(self, _entry: Any) -> None:
        self._populate_rows()

    def _on_row_selected(self, _listbox: Any, row: Any) -> None:
        if row is not None and getattr(row, "_padrelay_kind", None) in {"saved", "detected"}:
            self._clear_manual_state()
        self._update_select_sensitivity()

    def _on_row_activated(self, _listbox: Any, row: Any) -> None:
        if row is not None and getattr(row, "_padrelay_kind", None) in {"saved", "detected"}:
            self.listbox.select_row(row)
            self._confirm_current_selection()

    def _on_remove_saved(self, _button: Any, game_id: str) -> None:
        self._lib.remove(game_id)
        self._populate_rows()

    def _on_browse_clicked(self, _button: Any) -> None:
        chooser = self._gtk.FileChooserDialog(
            title="Select Game Executable",
            parent=self.dialog,
            action=self._gtk.FileChooserAction.OPEN,
        )
        chooser.add_buttons(
            "Cancel",
            self._gtk.ResponseType.CANCEL,
            "Open",
            self._gtk.ResponseType.OK,
        )
        exe_filter = self._gtk.FileFilter()
        exe_filter.set_name("Game Executables (*.exe, *.x86_64, *.AppImage, *.sh)")
        for pat in ("*.exe", "*.EXE", "*.x86_64", "*.x86", "*.bin", "*.AppImage", "*.sh"):
            exe_filter.add_pattern(pat)
        chooser.add_filter(exe_filter)

        all_filter = self._gtk.FileFilter()
        all_filter.set_name("All Files")
        all_filter.add_pattern("*")
        chooser.add_filter(all_filter)

        try:
            if chooser.run() == self._gtk.ResponseType.OK:
                filename = chooser.get_filename()
                if filename:
                    self.set_manual_executable(filename)
        finally:
            chooser.destroy()

    def set_manual_executable(self, exe_path: str | pathlib.Path) -> None:
        """Populate the inline manual executable confirmation card."""
        path_str = str(exe_path)
        self.listbox.unselect_all()
        self._manual_exe_path = path_str
        self.manual_name_entry.set_text(suggest_display_name(path_str))
        self.manual_path_label.set_text(path_str)
        self.manual_card.show_all()
        self.manual_name_entry.grab_focus()
        self._update_select_sensitivity()

    def _clear_manual_state(self) -> None:
        self._manual_exe_path = ""
        self.manual_name_entry.set_text("")
        self.manual_path_label.set_text("")
        self.manual_card.hide()

    def _on_clear_manual(self, _button: Any) -> None:
        self._clear_manual_state()
        self._update_select_sensitivity()

    def _update_select_sensitivity(self) -> None:
        if self._manual_exe_path:
            valid_name = bool(_sanitize_display_name(self.manual_name_entry.get_text()))
            self.select_btn.set_label("Add & Select")
            self.select_btn.set_sensitive(valid_name)
            return

        row = self.listbox.get_selected_row()
        kind = getattr(row, "_padrelay_kind", None) if row is not None else None
        if kind == "saved":
            self.select_btn.set_label("Select Game")
            self.select_btn.set_sensitive(True)
        elif kind == "detected":
            self.select_btn.set_label("Add & Select")
            self.select_btn.set_sensitive(True)
        else:
            self.select_btn.set_label("Select Game")
            self.select_btn.set_sensitive(False)

    def _on_activate_default(self, _widget: Any) -> None:
        if self.select_btn.get_sensitive():
            self._confirm_current_selection()

    def _on_confirm_clicked(self, _button: Any) -> None:
        self._confirm_current_selection()

    def _confirm_current_selection(self) -> None:
        if self._manual_exe_path:
            name = _sanitize_display_name(self.manual_name_entry.get_text())
            if not name:
                return
            exe = pathlib.Path(self._manual_exe_path)
            self._selected_game_id = self._lib.register_game(
                name,
                source="manual",
                exe_path=str(exe),
            )
            self.dialog.response(self._gtk.ResponseType.OK)
            return

        row = self.listbox.get_selected_row()
        if row is None:
            return
        kind = getattr(row, "_padrelay_kind", None)
        data = getattr(row, "_padrelay_data", None)
        if kind == "saved" and isinstance(data, GameEntry):
            self._selected_game_id = data.game_id
            self.dialog.response(self._gtk.ResponseType.OK)
        elif kind == "detected" and isinstance(data, DetectedGame):
            self._selected_game_id = self._lib.register_game(
                data.name,
                source=data.source,
                steam_appid=data.steam_appid,
                exe_path=data.exe_path,
                install_dir=data.install_dir,
                exe_names=data.exe_names,
                external_id=data.external_id,
            )
            self.dialog.response(self._gtk.ResponseType.OK)

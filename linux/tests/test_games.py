"""Isolated unit and GTK3 Xvfb tests for linux/gui/games.py.

Never reads or writes real user files ($HOME, /proc, ~/.config, etc.).
"""

from __future__ import annotations

import json
import os
import pathlib
import sqlite3
import subprocess
import sys
import tempfile
import threading
import unittest

# Add linux/gui to import path cleanly
_LINUX_DIR = pathlib.Path(__file__).resolve().parent.parent
_GUI_DIR = _LINUX_DIR / "gui"
if str(_GUI_DIR) not in sys.path:
    sys.path.insert(0, str(_GUI_DIR))

import games  # noqa: E402
from games import (  # noqa: E402
    GameLibrary,
    detect_heroic_games,
    detect_installed_games,
    detect_lutris_games,
    detect_steam_games,
    is_valid_game_id,
    make_safe_game_id,
    parse_vdf,
    suggest_display_name,
)


def _create_fake_proc_entry(
    proc_root: pathlib.Path,
    pid: int,
    *,
    cmdline: list[str] | bytes,
    environ: dict[str, str] | bytes | None = None,
    exe_target: str | None = None,
    comm: str | None = None,
) -> pathlib.Path:
    pdir = proc_root / str(pid)
    pdir.mkdir(parents=True, exist_ok=True)
    if isinstance(cmdline, bytes):
        (pdir / "cmdline").write_bytes(cmdline)
    else:
        raw_cmd = b"".join(arg.encode("utf-8") + b"\x00" for arg in cmdline)
        (pdir / "cmdline").write_bytes(raw_cmd)

    if environ is not None:
        if isinstance(environ, bytes):
            (pdir / "environ").write_bytes(environ)
        else:
            raw_env = b"".join(f"{k}={v}".encode("utf-8") + b"\x00" for k, v in environ.items())
            (pdir / "environ").write_bytes(raw_env)

    if exe_target is not None:
        exe_link = pdir / "exe"
        if exe_link.exists() or exe_link.is_symlink():
            exe_link.unlink()
        os.symlink(exe_target, exe_link)

    if comm is not None:
        (pdir / "comm").write_text(comm + "\n", encoding="utf-8")

    return pdir


def _build_fake_steam_home(home: pathlib.Path, extra_lib: pathlib.Path) -> None:
    steam_root = home / ".local" / "share" / "Steam"
    steamapps = steam_root / "steamapps"
    steamapps.mkdir(parents=True, exist_ok=True)
    (extra_lib / "steamapps").mkdir(parents=True, exist_ok=True)

    # Modern + extra libraryfolders.vdf
    (steamapps / "libraryfolders.vdf").write_text(
        f'''"libraryfolders"
{{
    "0"
    {{
        "path"        "{steam_root}"
        "apps"
        {{
            "1091500"   "12345"
        }}
    }}
    "1"
    {{
        "path"        "{extra_lib}"
    }}
}}
''',
        encoding="utf-8",
    )

    # Game in primary Steam library
    (steamapps / "appmanifest_1091500.acf").write_text(
        '''"AppState"
{
    "appid"         "1091500"
    "name"          "Cyberpunk 2077"
    "installdir"    "Cyberpunk 2077"
}
''',
        encoding="utf-8",
    )
    # Proton runtime — must be filtered out
    (steamapps / "appmanifest_1493710.acf").write_text(
        '''"AppState"
{
    "appid"         "1493710"
    "name"          "Proton - Experimental"
    "installdir"    "Proton - Experimental"
}
''',
        encoding="utf-8",
    )
    # Steamworks redistributable — must be filtered out
    (steamapps / "appmanifest_228980.acf").write_text(
        '''"AppState"
{
    "appid"         "228980"
    "name"          "Steamworks Common Redistributables"
    "installdir"    "Steamworks Shared"
}
''',
        encoding="utf-8",
    )
    # Game in secondary Steam library
    (extra_lib / "steamapps" / "appmanifest_1245620.acf").write_text(
        '''"AppState"
{
    "appid"         "1245620"
    "name"          "ELDEN RING"
    "installdir"    "ELDEN RING"
}
''',
        encoding="utf-8",
    )
    # Malformed ACF — must be ignored safely
    (steamapps / "appmanifest_999999.acf").write_text("not valid vdf {{{{", encoding="utf-8")


def _build_fake_heroic_home(home: pathlib.Path) -> None:
    heroic = home / ".config" / "heroic"
    leg = heroic / "legendaryConfig" / "legendary"
    leg.mkdir(parents=True, exist_ok=True)
    (leg / "installed.json").write_text(
        json.dumps(
            {
                "Sugar": {
                    "app_name": "Sugar",
                    "title": "Rocket League",
                    "install_path": "/games/heroic/RocketLeague",
                    "executable": "Binaries/Win64/RocketLeague.exe",
                }
            }
        ),
        encoding="utf-8",
    )

    gog = heroic / "gog_store"
    gog.mkdir(parents=True, exist_ok=True)
    (gog / "library.json").write_text(
        json.dumps({"games": [{"app_name": "1207658924", "title": "The Witcher 3"}]}),
        encoding="utf-8",
    )
    (gog / "installed.json").write_text(
        json.dumps(
            {
                "installed": [
                    {
                        "appName": "1207658924",
                        "install_path": "/games/gog/Witcher3",
                        "executable": "bin/x64/witcher3.exe",
                    }
                ]
            }
        ),
        encoding="utf-8",
    )

    sideload = heroic / "sideload_apps"
    sideload.mkdir(parents=True, exist_ok=True)
    (sideload / "library.json").write_text(
        json.dumps(
            {
                "games": [
                    {
                        "app_name": "custom1",
                        "title": "Hades Sideload",
                        "folder_name": "/games/sideload/Hades",
                        "install": {"executable": "/games/sideload/Hades/Hades.exe"},
                    }
                ]
            }
        ),
        encoding="utf-8",
    )


def _build_fake_lutris_home(home: pathlib.Path) -> None:
    db_dir = home / ".local" / "share" / "lutris"
    cfg_dir = home / ".config" / "lutris" / "games"
    db_dir.mkdir(parents=True, exist_ok=True)
    cfg_dir.mkdir(parents=True, exist_ok=True)

    db_path = db_dir / "pga.db"
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute(
            """
            CREATE TABLE games (
                id INTEGER PRIMARY KEY,
                name TEXT,
                slug TEXT,
                runner TEXT,
                executable TEXT,
                directory TEXT,
                configpath TEXT,
                installed INTEGER
            )
            """
        )
        conn.execute(
            "INSERT INTO games VALUES (1, 'Overwatch 2', 'overwatch-2', 'wine', '', '/games/lutris/ow2', 'ow2-123', 1)"
        )
        conn.execute(
            "INSERT INTO games VALUES (2, 'Uninstalled Game', 'uninstalled', 'wine', '/x.exe', '/games/u', '', 0)"
        )
        conn.commit()
    finally:
        conn.close()

    (cfg_dir / "ow2-123.yml").write_text(
        """game:
  exe: /games/lutris/ow2/drive_c/Program Files/Overwatch/Overwatch.exe
  working_dir: /games/lutris/ow2
""",
        encoding="utf-8",
    )


class TestVdfAndIds(unittest.TestCase):
    def test_parse_vdf_nested_and_escaped(self) -> None:
        sample = r'''
        // comment line
        "AppState"
        {
            "appid"     "367520"
            "name"      "Hollow \"Knight\""
            "nested"
            {
                "path"  "/mnt/drive\\games"
            }
        }
        '''
        parsed = parse_vdf(sample)
        self.assertEqual(parsed["AppState"]["appid"], "367520")
        self.assertEqual(parsed["AppState"]["name"], 'Hollow "Knight"')
        self.assertEqual(parsed["AppState"]["nested"]["path"], "/mnt/drive\\games")

    def test_safe_game_id_rules(self) -> None:
        self.assertTrue(is_valid_game_id("cyberpunk-2077"))
        self.assertTrue(is_valid_game_id("steam_1091500"))
        self.assertFalse(is_valid_game_id("default"))
        self.assertFalse(is_valid_game_id("DEFAULT"))
        self.assertFalse(is_valid_game_id(""))
        self.assertFalse(is_valid_game_id("../escape"))
        self.assertFalse(is_valid_game_id("a/b"))
        self.assertFalse(is_valid_game_id("a\\b"))
        self.assertFalse(is_valid_game_id("foo.conf"))
        self.assertFalse(is_valid_game_id("Upper"))

        # Never yields "default" and handles collisions & non-ASCII
        self.assertNotEqual(make_safe_game_id("Default", []), "default")
        self.assertEqual(make_safe_game_id("Default", [], steam_appid="1234"), "steam-1234")
        self.assertEqual(make_safe_game_id("日本語", [], steam_appid="555"), "steam-555")
        self.assertEqual(make_safe_game_id("Hades", ["hades", "hades-2"]), "hades-3")

    def test_suggest_display_name(self) -> None:
        self.assertEqual(suggest_display_name("/games/Celeste/Celeste.bin.x86_64"), "Celeste")
        self.assertEqual(suggest_display_name("/games/Hades/x64/Game.exe"), "Hades")
        self.assertEqual(suggest_display_name("/games/Demo/MyGame-Win64-Shipping.exe"), "MyGame")


class TestLocalDetection(unittest.TestCase):
    def test_steam_heroic_lutris_detection_isolated(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            fake_home = base / "home"
            extra_lib = base / "mnt_steam_lib"
            fake_home.mkdir()
            _build_fake_steam_home(fake_home, extra_lib)
            _build_fake_heroic_home(fake_home)
            _build_fake_lutris_home(fake_home)

            steam = detect_steam_games([fake_home])
            steam_map = {g.steam_appid: g for g in steam}
            self.assertEqual(set(steam_map.keys()), {"1091500", "1245620"})
            self.assertEqual(steam_map["1091500"].name, "Cyberpunk 2077")
            self.assertEqual(steam_map["1245620"].name, "ELDEN RING")

            heroic = detect_heroic_games([fake_home])
            heroic_names = {g.name for g in heroic}
            self.assertEqual(heroic_names, {"Rocket League", "The Witcher 3", "Hades Sideload"})

            lutris = detect_lutris_games([fake_home])
            self.assertEqual(len(lutris), 1)
            self.assertEqual(lutris[0].name, "Overwatch 2")
            self.assertTrue(lutris[0].exe_path.endswith("Overwatch.exe"))

            all_games = detect_installed_games([fake_home])
            self.assertEqual(len(all_games), 6)


class TestGameLibraryStorageAndProc(unittest.TestCase):
    def test_profiles_path_persistence_and_safety(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp) / "padrelay_cfg"
            lib = GameLibrary(root, proc_root=pathlib.Path(tmp) / "proc", search_homes=[])
            self.assertEqual(lib.profiles(), {})

            gid1 = lib.register_game("Cyberpunk 2077", source="steam", steam_appid="1091500")
            gid2 = lib.register_game("Default", source="manual", exe_path="/games/Default/app.exe")
            self.assertNotEqual(gid2, "default")
            self.assertTrue(is_valid_game_id(gid1))
            self.assertTrue(is_valid_game_id(gid2))

            # Deduplication on Steam AppID and EXE path
            self.assertEqual(
                lib.register_game("Cyberpunk 2077", source="steam", steam_appid="1091500"),
                gid1,
            )
            self.assertEqual(
                lib.register_game("Other Name", source="manual", exe_path="Z:\\games\\Default\\APP.EXE"),
                gid2,
            )

            # Path safety
            conf_path = lib.path(gid1)
            self.assertEqual(conf_path.parent, root / "games")
            self.assertEqual(conf_path.suffix, ".conf")
            self.assertTrue(conf_path.parent.is_dir())
            conf_path.write_text("[general]\nname = Cyberpunk 2077\n", encoding="utf-8")

            for bad in ("default", "DEFAULT", "", "../evil", "a/b", "a\\b", "foo.conf", "x\x00y"):
                with self.assertRaises(ValueError):
                    lib.path(bad)

            # Persistence in a fresh instance & exclusion of injected "default"
            meta = json.loads((root / "games.json").read_text(encoding="utf-8"))
            meta["games"]["default"] = {"id": "default", "name": "Default"}
            (root / "games.json").write_text(json.dumps(meta), encoding="utf-8")

            lib2 = GameLibrary(root, proc_root=pathlib.Path(tmp) / "proc", search_homes=[])
            profs = lib2.profiles()
            self.assertNotIn("default", profs)
            self.assertEqual(profs[gid1], "Cyberpunk 2077")
            self.assertEqual(profs[gid2], "Default")

            # Remove association leaves .conf intact
            self.assertTrue(lib2.remove(gid1))
            self.assertNotIn(gid1, lib2.profiles())
            self.assertTrue(conf_path.is_file())

    def test_corrupt_metadata_recovery(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp) / "cfg"
            root.mkdir()
            (root / "games.json").write_text("{corrupt json", encoding="utf-8")
            lib = GameLibrary(root, proc_root=pathlib.Path(tmp) / "proc", search_homes=[])
            self.assertEqual(lib.profiles(), {})
            self.assertEqual(lib.running(), "")

    def test_proc_matching_steam_proton_wine_native_and_filters(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            root = base / "cfg"
            proc = base / "proc"
            proc.mkdir()

            lib = GameLibrary(root, proc_root=proc, search_homes=[])
            # Empty library fast path
            self.assertEqual(lib.running(), "")

            gid_steam = lib.register_game(
                "Elden Ring",
                source="steam",
                steam_appid="1245620",
                install_dir="/steam/steamapps/common/ELDEN RING",
            )
            gid_wine = lib.register_game(
                "Hades",
                source="manual",
                exe_path="/home/player/Games/Hades/x64/Hades.exe",
            )
            gid_drive_c = lib.register_game(
                "Overwatch 2",
                source="lutris",
                exe_path="/home/player/Games/ow2/drive_c/Program Files/Overwatch/Overwatch.exe",
                install_dir="/home/player/Games/ow2",
            )
            gid_native = lib.register_game(
                "Celeste",
                source="manual",
                exe_path="/home/player/Games/Celeste/Celeste.bin.x86_64",
            )

            # Non-matching process + CLI tool inspecting exe should NOT match
            _create_fake_proc_entry(proc, 1001, cmdline=["/usr/bin/ls", "/home/player/Games/Hades/x64/Hades.exe"])
            _create_fake_proc_entry(
                proc,
                1002,
                cmdline=["wineserver"],
                environ={"SteamAppId": "1245620"},
            )
            _create_fake_proc_entry(
                proc,
                1003,
                cmdline=["C:\\windows\\system32\\services.exe"],
                environ={"SteamAppId": "1245620"},
            )
            self.assertEqual(lib.running(), "")

            # 1. Steam Proton game via environ + wine64-preloader exe + Windows Z:\ cmdline
            p_proton = _create_fake_proc_entry(
                proc,
                2001,
                cmdline=["Z:\\steam\\steamapps\\common\\ELDEN RING\\Game\\eldenring.exe -fullscreen"],
                environ={"PATH": "/usr/bin", "SteamAppId": "1245620", "STEAM_COMPAT_APP_ID": "1245620"},
                exe_target="/steam/proton/dist/bin/wine64-preloader",
                comm="eldenring.exe",
            )
            self.assertEqual(lib.running(), gid_steam)

            # Remove proton process -> none running
            for f in p_proton.iterdir():
                f.unlink()
            p_proton.rmdir()
            self.assertEqual(lib.running(), "")

            # 2. Steam reaper launch
            p_reaper = _create_fake_proc_entry(
                proc,
                2002,
                cmdline=["/home/player/.local/share/Steam/ubuntu12_32/reaper", "SteamLaunch", "AppId=1245620", "--", "/bin/true"],
            )
            self.assertEqual(lib.running(), gid_steam)
            (p_reaper / "cmdline").unlink()
            p_reaper.rmdir()

            # 3. Manual Windows .exe under Wine with Z:\ path & space-args quirk
            p_wine = _create_fake_proc_entry(
                proc,
                2003,
                cmdline=["Z:\\home\\player\\Games\\Hades\\x64\\Hades.exe /UseSwapEffectFlipDiscard"],
                exe_target="/usr/bin/wine64-preloader",
            )
            self.assertEqual(lib.running(), gid_wine)
            (p_wine / "cmdline").unlink()
            (p_wine / "exe").unlink()
            p_wine.rmdir()

            # 4. Wine C:\ drive_c prefix match
            p_dc = _create_fake_proc_entry(
                proc,
                2004,
                cmdline=["C:\\Program Files\\Overwatch\\Overwatch.exe"],
                exe_target="/usr/bin/wine64-preloader",
            )
            self.assertEqual(lib.running(), gid_drive_c)
            (p_dc / "cmdline").unlink()
            (p_dc / "exe").unlink()
            p_dc.rmdir()

            # 5. Native Linux binary under gamemoderun wrapper
            p_nat = _create_fake_proc_entry(
                proc,
                2005,
                cmdline=["gamemoderun", "/home/player/Games/Celeste/Celeste.bin.x86_64"],
            )
            self.assertEqual(lib.running(), gid_native)
            (p_nat / "cmdline").unlink()
            p_nat.rmdir()

            # 6. Worker thread call works cleanly
            worker_results: list[str] = []
            _create_fake_proc_entry(
                proc,
                2006,
                cmdline=["/home/player/Games/Celeste/Celeste.bin.x86_64"],
                exe_target="/home/player/Games/Celeste/Celeste.bin.x86_64",
            )

            def _worker() -> None:
                worker_results.append(lib.running())

            t = threading.Thread(target=_worker)
            t.start()
            t.join(timeout=5)
            self.assertEqual(worker_results, [gid_native])

    def test_running_does_not_import_gtk(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            code = (
                "import pathlib, sys; "
                f"sys.path.insert(0, {str(_GUI_DIR)!r}); "
                "from games import GameLibrary; "
                f"lib = GameLibrary(pathlib.Path({tmp!r}) / 'cfg', proc_root=pathlib.Path({tmp!r}) / 'proc', search_homes=[]); "
                "lib.register_game('Demo', source='steam', steam_appid='123'); "
                "res = lib.running(); "
                "assert res == '', res; "
                "assert 'gi' not in sys.modules, 'gi was imported by running()'"
            )
            proc = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=False)
            self.assertEqual(proc.returncode, 0, msg=proc.stderr + proc.stdout)


def _has_gtk_display() -> bool:
    if not (os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY")):
        return False
    try:
        import gi

        gi.require_version("Gtk", "3.0")
        from gi.repository import Gtk

        ok, _ = Gtk.init_check([])
        return bool(ok)
    except Exception:
        return False


@unittest.skipUnless(_has_gtk_display(), "GTK3 display not available (run under xvfb-run)")
class TestGtkGameChooserDialog(unittest.TestCase):
    def test_modal_choose_detected_saved_search_manual_remove_and_cancel(self) -> None:
        import gi

        gi.require_version("Gtk", "3.0")
        from gi.repository import GLib, Gtk

        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            fake_home = base / "home"
            extra_lib = base / "extra"
            fake_home.mkdir()
            _build_fake_steam_home(fake_home, extra_lib)
            _build_fake_heroic_home(fake_home)
            _build_fake_lutris_home(fake_home)

            lib = GameLibrary(base / "cfg", proc_root=base / "proc", search_homes=[fake_home])
            parent = Gtk.Window(title="Test Parent")
            try:
                # 1. Inspect dialog widget structure, CSS classes, search, and select detected Steam game
                gtk, gdk, pango = games._require_gtk()
                dlg = games._GameChooserDialog(lib, parent, gtk, gdk, pango)
                try:
                    self.assertTrue(dlg.dialog.get_style_context().has_class("padrelay-game-dialog"))
                    self.assertTrue(dlg.select_btn.get_style_context().has_class("suggested-action"))
                    self.assertFalse(dlg.select_btn.get_sensitive())

                    # Search by Steam AppID filters down to Cyberpunk 2077
                    dlg.search_entry.set_text("1091500")
                    while Gtk.events_pending():
                        Gtk.main_iteration_do(False)
                    detected_rows = [
                        r for r in dlg.listbox.get_children() if getattr(r, "_padrelay_kind", None) == "detected"
                    ]
                    self.assertEqual(len(detected_rows), 1)
                    self.assertEqual(detected_rows[0]._padrelay_data.name, "Cyberpunk 2077")

                    # Select and confirm via scheduled idle callback inside real modal run()
                    def _pick_first() -> bool:
                        dlg.listbox.select_row(detected_rows[0])
                        self.assertTrue(dlg.select_btn.get_sensitive())
                        dlg.select_btn.clicked()
                        return False

                    GLib.idle_add(_pick_first)
                    chosen_id = dlg.run_chooser()
                finally:
                    dlg.destroy()

                self.assertIsNotNone(chosen_id)
                assert chosen_id is not None
                self.assertEqual(lib.profiles(), {chosen_id: "Cyberpunk 2077"})
                self.assertTrue(lib.path(chosen_id).parent.is_dir())

                # 2. Re-open: Cyberpunk 2077 appears under Saved (not duplicated in Detected),
                #    test manual executable association flow
                dlg2 = games._GameChooserDialog(lib, parent, gtk, gdk, pango)
                try:
                    saved_rows = [
                        r for r in dlg2.listbox.get_children() if getattr(r, "_padrelay_kind", None) == "saved"
                    ]
                    detected_rows = [
                        r for r in dlg2.listbox.get_children() if getattr(r, "_padrelay_kind", None) == "detected"
                    ]
                    self.assertEqual(len(saved_rows), 1)
                    self.assertNotIn("Cyberpunk 2077", {r._padrelay_data.name for r in detected_rows})

                    fake_exe = base / "CustomGame" / "MyGame.exe"
                    fake_exe.parent.mkdir()
                    fake_exe.write_bytes(b"MZ")

                    def _pick_manual() -> bool:
                        dlg2.set_manual_executable(fake_exe)
                        self.assertTrue(dlg2.manual_card.get_visible())
                        self.assertEqual(dlg2.manual_name_entry.get_text(), "MyGame")
                        dlg2.manual_name_entry.set_text("My Custom Game")
                        self.assertTrue(dlg2.select_btn.get_sensitive())
                        dlg2.select_btn.clicked()
                        return False

                    GLib.idle_add(_pick_manual)
                    manual_id = dlg2.run_chooser()
                finally:
                    dlg2.destroy()

                self.assertIsNotNone(manual_id)
                assert manual_id is not None
                self.assertIn(manual_id, lib.profiles())
                self.assertEqual(lib.profiles()[manual_id], "My Custom Game")

                # 3. Test remove association button + Cancel returning None via public choose()
                dlg3 = games._GameChooserDialog(lib, parent, gtk, gdk, pango)
                try:
                    dlg3._on_remove_saved(None, manual_id)
                    self.assertNotIn(manual_id, lib.profiles())
                    GLib.idle_add(lambda: (dlg3.cancel_btn.clicked(), False)[1])
                    self.assertIsNone(dlg3.run_chooser())
                finally:
                    dlg3.destroy()

                # 4. Test public GameLibrary.choose(parent) returning None on immediate cancel
                orig_cls = games._GameChooserDialog

                class _AutoCancelDialog(orig_cls):
                    def run_chooser(self) -> str | None:
                        GLib.idle_add(lambda: (self.cancel_btn.clicked(), False)[1])
                        return super().run_chooser()

                games._GameChooserDialog = _AutoCancelDialog  # type: ignore[misc]
                try:
                    self.assertIsNone(lib.choose(parent))
                finally:
                    games._GameChooserDialog = orig_cls  # type: ignore[misc]
            finally:
                parent.destroy()
                while Gtk.events_pending():
                    Gtk.main_iteration_do(False)


if __name__ == "__main__":
    unittest.main()

//! Isolated synthetic tests for local game discovery, validation, and matching.
//!
//! All fixtures live inside `tempfile::TempDir`; tests never read real user
//! home/registry data or enumerate real OS processes.

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::discover::{Catalog, parse_gaming_root, parse_microsoft_game_config};
use super::match_proc::{
    ProcIndex, drive_c_suffix, match_windows_foreground, normalize_linux_exe_key,
    normalize_windows_path, split_wine_exe_token,
};
use super::select::{find_game_executables, relative_file_inside};
use super::vdf::{MAX_VDF_BYTES, parse_vdf};
use super::{running, valid_executable};

fn write_fixture(path: &Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture parent dir");
    }
    fs::write(path, content).expect("write fixture");
}

#[cfg(unix)]
fn write_exec_fixture(path: &Path, content: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    write_fixture(path, content);
    let mut perms = fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

#[test]
fn running_empty_list_returns_none_immediately() {
    assert_eq!(running(&[]), None);
}

#[test]
fn vdf_parser_handles_nested_comments_escapes_and_limits() {
    let doc = "\u{feff}// comment\n\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\"C:\\\\Games\\\\Steam\"\n\t}\n\t\"1\"\t\"D:\\\\Old\\\\Steam\"\n}\n";
    let parsed = parse_vdf(doc);
    let lf = parsed.get_ci("LIBRARYFOLDERS").expect("libraryfolders");
    assert_eq!(
        lf.get_ci("0").and_then(|v| v.get_str_ci("path")),
        Some(r"C:\Games\Steam")
    );
    assert_eq!(lf.get_str_ci("1"), Some(r"D:\Old\Steam"));

    // Oversized input returns empty map safely without panicking.
    let huge = "a".repeat(MAX_VDF_BYTES + 1);
    assert!(parse_vdf(&huge).as_map().is_some_and(|m| m.is_empty()));

    // Deeply nested input stays bounded and terminates cleanly.
    let deep = "k { ".repeat(80) + &" }".repeat(80);
    let _ = parse_vdf(&deep);
}

#[test]
fn valid_executable_checks_constraints() {
    let dir = TempDir::new().expect("tempdir");

    // Relative paths and missing files are rejected.
    assert!(!valid_executable(Path::new("game.exe")));
    assert!(!valid_executable(&dir.path().join("missing.exe")));
    assert!(!valid_executable(dir.path()));

    let exe = dir.path().join("MyGame.exe");
    write_fixture(&exe, b"MZ");
    assert!(valid_executable(&exe));

    let txt = dir.path().join("readme.txt");
    write_fixture(&txt, b"hello");
    assert!(!valid_executable(&txt));

    #[cfg(windows)]
    {
        let ads = PathBuf::from(format!("{}:stream.exe", exe.display()));
        assert!(!valid_executable(&ads));
    }

    #[cfg(unix)]
    {
        // Native ELF with +x is valid; without +x is rejected.
        let native = dir.path().join("mygame.x86_64");
        write_exec_fixture(&native, b"\x7fELF\x02\x01\x01\x00");
        assert!(valid_executable(&native));

        let non_exec = dir.path().join("data.bin");
        write_fixture(&non_exec, b"\x7fELF\x02\x01\x01\x00");
        assert!(!valid_executable(&non_exec));

        // Shared libraries are rejected even if executable bit is set.
        let so = dir.path().join("libfoo.so.1");
        write_exec_fixture(&so, b"\x7fELF\x02\x01\x01\x00");
        assert!(!valid_executable(&so));

        // Wine .exe without +x is accepted on Linux.
        let wine_exe = dir.path().join("WineTitle.EXE");
        write_fixture(&wine_exe, b"MZ");
        assert!(valid_executable(&wine_exe));
    }
}

#[test]
fn select_filters_helpers_and_ranks_packaged_builds() {
    let dir = TempDir::new().expect("tempdir");
    let shipping = dir
        .path()
        .join("Client")
        .join("Binaries")
        .join("Win64")
        .join("Arena-Win64-Shipping.exe");

    for rel in [
        "unins000.exe",
        "UnityCrashHandler64.exe",
        "EasyAntiCheat_Setup.exe",
        "Launcher.exe",
        "Engine/Binaries/Unrelated.exe",
        "Installers/Arena.exe",
        "Support/Arena.exe",
        "Other.txt",
    ] {
        write_fixture(&dir.path().join(rel), b"MZ");
    }
    write_fixture(&shipping, b"MZ");

    let got = find_game_executables(
        dir.path(),
        "Arena",
        "Steam",
        &["Launcher.exe", "../bad.exe"],
    );
    assert_eq!(got, vec![shipping.clone()]);
    let other = dir.path().join("Arena-DX12.exe");
    write_fixture(&other, b"MZ");
    write_fixture(&dir.path().join("OtherGame.exe"), b"MZ");
    let (first, aliases) = super::select::launch_files(dir.path(), "Arena", "Steam", &[]).unwrap();
    let files = std::iter::once(first).chain(aliases).collect::<Vec<_>>();
    assert!(files.contains(&shipping));
    assert!(files.contains(&other));
    assert_eq!(files.len(), 2);

    // Helper-only installation yields no plausible executables.
    let helper_dir = TempDir::new().expect("tempdir");
    for rel in [
        "Setup.exe",
        "Uninstall.exe",
        "GameLauncher.exe",
        "Start_Protected_Game.exe",
        "Game_EAC.exe",
        "CrashReportClient.exe",
        "__Installer/Game.exe",
    ] {
        write_fixture(&helper_dir.path().join(rel), b"MZ");
    }
    let none = find_game_executables(helper_dir.path(), "Game", "Steam", &["Setup.exe"]);
    assert!(none.is_empty());
}

#[test]
fn relative_file_inside_blocks_traversal() {
    let dir = TempDir::new().expect("tempdir");
    assert!(relative_file_inside(dir.path(), "../outside.exe").is_none());
    assert!(relative_file_inside(dir.path(), "a/../../outside.exe").is_none());
    assert!(relative_file_inside(dir.path(), "bad\0name.exe").is_none());
    assert!(relative_file_inside(dir.path(), "").is_none());
    assert_eq!(
        relative_file_inside(dir.path(), "bin/game.exe"),
        Some(PathBuf::from("bin").join("game.exe"))
    );
}

#[test]
fn catalog_discovers_synthetic_steam_libraries_and_skips_runtimes() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().join("Steam");
    let second = tmp.path().join("Library2");
    fs::create_dir_all(root.join("steamapps")).expect("mkdir");
    fs::create_dir_all(second.join("steamapps")).expect("mkdir");

    let lib_vdf = format!(
        "\"libraryfolders\"\n{{\n  \"0\" {{ \"path\" \"{}\" }}\n  \"1\" {{ \"path\" \"{}\" }}\n}}\n",
        root.to_string_lossy().replace('\\', "\\\\"),
        second.to_string_lossy().replace('\\', "\\\\"),
    );
    write_fixture(
        &root.join("steamapps/libraryfolders.vdf"),
        lib_vdf.as_bytes(),
    );

    let write_acf = |base: &Path, id: &str, name: &str, installdir: &str, flags: &str| {
        let acf = format!(
            "\"AppState\"\n{{\n  \"appid\" \"{id}\"\n  \"name\" \"{name}\"\n  \"installdir\" \"{installdir}\"\n  \"StateFlags\" \"{flags}\"\n}}\n"
        );
        write_fixture(
            &base.join("steamapps").join(format!("appmanifest_{id}.acf")),
            acf.as_bytes(),
        );
    };

    write_acf(&root, "100", "Zebra Quest", "Zebra", "4");
    write_acf(&second, "200", "Alpha Drift", "Alpha", "6");
    write_acf(&root, "300", "Downloading Game", "Loading", "512");
    write_acf(&root, "400", "Escape Attempt", "..", "4");
    write_acf(
        &root,
        "228980",
        "Steamworks Common Redistributables",
        "Redist",
        "4",
    );
    write_acf(&root, "1493710", "Proton Experimental", "Proton", "4");
    write_acf(&root, "999999", "Proton 10.0", "Proton10", "4");

    let zebra_exe = root.join("steamapps/common/Zebra/ZebraQuest.exe");
    write_fixture(&zebra_exe, b"MZ");
    let alpha_exe = second.join("steamapps/common/Alpha/AlphaDrift.exe");
    write_fixture(&alpha_exe, b"MZ");
    write_fixture(&root.join("steamapps/common/Loading/Loading.exe"), b"MZ");
    write_fixture(&root.join("steamapps/common/Proton/proton.exe"), b"MZ");

    let mut catalog = Catalog::default();
    catalog.scan_steam_root(&root);
    let games = catalog.into_sorted();

    assert_eq!(games.len(), 2);
    assert_eq!(games[0].title, "Alpha Drift");
    assert_eq!(games[0].store, "Steam");
    assert_eq!(games[0].executable, alpha_exe);
    assert_eq!(games[1].title, "Zebra Quest");
    assert_eq!(games[1].executable, zebra_exe);
}

#[test]
fn catalog_discovers_synthetic_epic_and_heroic_and_lutris() {
    let tmp = TempDir::new().expect("tempdir");

    // Epic .item manifests
    let epic_manifests = tmp.path().join("EpicManifests");
    let epic_game_dir = tmp.path().join("EpicGame");
    let epic_exe = epic_game_dir.join("bin").join("StarRunner.exe");
    write_fixture(&epic_exe, b"MZ");
    let epic_json = format!(
        "\u{feff}{{\"DisplayName\":\"Star Runner\",\"InstallLocation\":{},\"LaunchExecutable\":\"bin/StarRunner.exe\",\"AppName\":\"star\",\"MainGameAppName\":\"star\",\"bIsIncompleteInstall\":false}}",
        serde_json::to_string(&epic_game_dir.to_string_lossy()).expect("json"),
    );
    write_fixture(&epic_manifests.join("star.item"), epic_json.as_bytes());
    let dlc_json = format!(
        "{{\"DisplayName\":\"Star DLC\",\"InstallLocation\":{},\"LaunchExecutable\":\"bin/StarRunner.exe\",\"AppName\":\"dlc\",\"MainGameAppName\":\"star\",\"bIsIncompleteInstall\":false}}",
        serde_json::to_string(&epic_game_dir.to_string_lossy()).expect("json"),
    );
    write_fixture(&epic_manifests.join("dlc.item"), dlc_json.as_bytes());

    // Heroic Legendary + GOG + Sideload
    let heroic = tmp.path().join("heroic");
    let heroic_epic_dir = tmp.path().join("HeroicEpic");
    let heroic_epic_exe = heroic_epic_dir.join("Nebula.exe");
    write_fixture(&heroic_epic_exe, b"MZ");
    let legendary_json = format!(
        "{{\"nebula\":{{\"title\":\"Nebula\",\"install_path\":{},\"executable\":\"Nebula.exe\"}}}}",
        serde_json::to_string(&heroic_epic_dir.to_string_lossy()).expect("json"),
    );
    write_fixture(
        &heroic.join("legendaryConfig/legendary/installed.json"),
        legendary_json.as_bytes(),
    );

    let gog_dir = tmp.path().join("HeroicGOG");
    let gog_exe = gog_dir.join("Chronicle.exe");
    write_fixture(&gog_exe, b"MZ");
    write_fixture(
        &heroic.join("gog_store/library.json"),
        br#"{"games":[{"app_name":"12345","title":"Chronicle"}]}"#,
    );
    let gog_inst = format!(
        "{{\"installed\":[{{\"appName\":\"12345\",\"install_path\":{},\"executable\":\"Chronicle.exe\"}}]}}",
        serde_json::to_string(&gog_dir.to_string_lossy()).expect("json"),
    );
    write_fixture(
        &heroic.join("gog_store/installed.json"),
        gog_inst.as_bytes(),
    );

    // Lutris YAML
    let lutris_games = tmp.path().join("lutris/games");
    let lutris_dir = tmp.path().join("LutrisTitle");
    let lutris_exe = lutris_dir.join("PixelForge.exe");
    write_fixture(&lutris_exe, b"MZ");
    let yml = format!(
        "name: Pixel Forge\ngame:\n  exe: {}\n  working_dir: {}\n",
        lutris_exe.display(),
        lutris_dir.display(),
    );
    write_fixture(
        &lutris_games.join("pixel-forge-1700000000.yml"),
        yml.as_bytes(),
    );

    let mut catalog = Catalog::default();
    catalog.scan_epic_manifests(&epic_manifests);
    catalog.scan_heroic_dir(&heroic);
    catalog.scan_lutris_games_dir(&lutris_games);
    let games = catalog.into_sorted();

    assert_eq!(games.len(), 4);
    assert_eq!(games[0].title, "Chronicle");
    assert_eq!(games[0].store, "Heroic");
    assert_eq!(games[1].title, "Nebula");
    assert_eq!(games[1].store, "Heroic");
    assert_eq!(games[2].title, "Pixel Forge");
    assert_eq!(games[2].store, "Lutris");
    assert_eq!(games[3].title, "Star Runner");
    assert_eq!(games[3].store, "Epic Games");
}

#[test]
fn xbox_gaming_root_and_config_parsing() {
    let mut data = b"RGBX\x01\x00\x00\x00".to_vec();
    for unit in "XboxGames".encode_utf16().chain(std::iter::once(0)) {
        data.extend_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(parse_gaming_root(&data).as_deref(), Some("XboxGames"));
    assert_eq!(parse_gaming_root(b"NOPE\x01\x00\x00\x00"), None);

    let xml = r#"<Game><ShellVisuals DefaultDisplayName="Sky &amp; Sea"/><ExecutableList><Executable Name="SkySea.exe"/><Executable Name="Alt.exe"/></ExecutableList></Game>"#;
    let (title, exes) = parse_microsoft_game_config(xml);
    assert_eq!(title.as_deref(), Some("Sky & Sea"));
    assert_eq!(exes, vec!["SkySea.exe", "Alt.exe"]);

    // End-to-end synthetic Xbox drive scan (works on Windows; on Unix uses TempDir root).
    let drive = TempDir::new().expect("tempdir");
    write_fixture(&drive.path().join(".GamingRoot"), &data);
    let content = drive.path().join("XboxGames/Summit/Content");
    write_fixture(
        &content.join("MicrosoftGame.config"),
        br#"<Game><ShellVisuals DefaultDisplayName="ms-resource:Name"/><ExecutableList><Executable Name="Summit.exe"/></ExecutableList></Game>"#,
    );
    write_fixture(&content.join("Summit.exe"), b"MZ");

    let mut catalog = Catalog::default();
    catalog.scan_xbox_drive(drive.path());
    let games = catalog.into_sorted();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].title, "Summit");
    assert_eq!(games[0].store, "Xbox");
    assert_eq!(games[0].executable, content.join("Summit.exe"));
}

#[test]
fn windows_foreground_matching_is_exact_and_case_insensitive() {
    let list = vec![
        PathBuf::from(r"C:\Games\Alpha\Alpha.exe"),
        PathBuf::from(r"D:\Steam\steamapps\common\Beta\Binaries\Win64\Beta.exe"),
    ];
    assert_eq!(
        match_windows_foreground(Path::new(r"\\?\c:\games\alpha\ALPHA.EXE"), &list),
        Some(0)
    );
    assert_eq!(
        match_windows_foreground(
            Path::new(r"d:/steam/steamapps/common/beta/binaries/win64/beta.exe"),
            &list
        ),
        Some(1)
    );
    assert_eq!(
        match_windows_foreground(Path::new(r"C:\Games\Other\Alpha.exe"), &list),
        None
    );
    assert_eq!(
        normalize_windows_path(Path::new(r"\\?\C:\Games\.\Sub\..\Game.exe")),
        r"c:\games\game.exe"
    );
}

#[test]
fn linux_proc_matching_handles_native_wine_proton_and_avoids_false_positives() {
    let list = vec![
        PathBuf::from("/games/native/Hades.x86_64"),
        PathBuf::from("/home/player/.local/share/Steam/steamapps/common/Elden/Game/elden.exe"),
        PathBuf::from("/home/player/prefixes/rpg/drive_c/Games/RPG/RPG.exe"),
    ];
    let idx = ProcIndex::build(&list);

    // 1. Native binary via /proc/<pid>/exe
    assert_eq!(
        idx.match_process(
            Some("/games/native/Hades.x86_64"),
            &["./Hades.x86_64".to_owned()],
            None,
        ),
        Some((1, 0))
    );

    // 2. Proton/Wine preloader with Z:\ path and inline args in argv[0]
    assert_eq!(
        idx.match_process(
            Some("/opt/proton/bin/wine64-preloader"),
            &[
                r"Z:\home\player\.local\share\Steam\steamapps\common\Elden\Game\Elden.exe -fullscreen"
                    .to_owned()
            ],
            None,
        ),
        Some((1, 1))
    );

    // 3. Wine prefix C:\ path matching drive_c suffix
    assert_eq!(
        idx.match_process(
            Some("/usr/bin/wine64-preloader"),
            &[r"C:\Games\RPG\rpg.exe".to_owned()],
            None,
        ),
        Some((2, 2))
    );

    // 4. Proton launcher wrapper (`python3 .../proton waitforexitandrun <exe>`)
    assert_eq!(
        idx.match_process(
            Some("/usr/bin/python3"),
            &[
                "python3".to_owned(),
                "/opt/steam/Proton/proton".to_owned(),
                "waitforexitandrun".to_owned(),
                "/home/player/.local/share/Steam/steamapps/common/Elden/Game/elden.exe".to_owned(),
                "--other".to_owned(),
                "/games/native/Hades.x86_64".to_owned(),
            ],
            None,
        ),
        Some((1, 1))
    );

    // 5. Arbitrary command args (cat/grep/vim/sh/python) must NOT false-positive
    assert_eq!(
        idx.match_process(
            Some("/usr/bin/cat"),
            &["cat".to_owned(), "/games/native/Hades.x86_64".to_owned(),],
            None,
        ),
        None
    );
    assert_eq!(
        idx.match_process(
            Some("/usr/bin/python3"),
            &[
                "python3".to_owned(),
                "/tmp/inspector.py".to_owned(),
                "/home/player/.local/share/Steam/steamapps/common/Elden/Game/elden.exe".to_owned(),
            ],
            None,
        ),
        None
    );

    // 6. Wine/Steam background helpers must NOT match
    assert_eq!(
        idx.match_process(
            Some("/opt/proton/bin/wine64-preloader"),
            &[r"C:\windows\system32\services.exe".to_owned()],
            None,
        ),
        None
    );

    // 7. Helper normalization sanity checks
    assert_eq!(
        split_wine_exe_token(r"Z:\games\Foo.exe --arg"),
        r"Z:\games\Foo.exe"
    );
    assert_eq!(
        normalize_linux_exe_key(r"Z:\Games\Foo\Bar.EXE"),
        "/games/foo/bar.exe"
    );
    assert_eq!(
        drive_c_suffix(r"C:\Games\RPG\RPG.exe").as_deref(),
        Some("drive_c/games/rpg/rpg.exe")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_synthetic_proc_tree_scan_respects_uid_and_pid() {
    use std::os::unix::fs::symlink;

    use super::Focus;

    let tmp = TempDir::new().expect("tempdir");
    let fake_proc = tmp.path().join("proc");
    let game_bin = tmp.path().join("games/Hollow/hollow.x86_64");
    write_exec_fixture(&game_bin, b"\x7fELF\x02\x01\x01\x00");

    let my_uid = unsafe { libc::geteuid() };
    let my_pid = 1000u32;
    let index = ProcIndex::build(std::slice::from_ref(&game_bin));

    // Our own PID should be skipped even if it points at the game.
    let self_pid = fake_proc.join("1000");
    write_fixture(&self_pid.join("cmdline"), b"/games/Hollow/hollow.x86_64\0");
    symlink(&game_bin, self_pid.join("exe")).expect("symlink self");

    // Unrelated helper process (`cat <game_bin>`) should be ignored.
    let cat_pid = fake_proc.join("2000");
    write_fixture(
        &cat_pid.join("cmdline"),
        format!("cat\0{}\0", game_bin.display()).as_bytes(),
    );
    symlink("/bin/cat", cat_pid.join("exe")).expect("symlink cat");

    assert_eq!(index.search(&fake_proc, my_pid, my_uid, None), Focus::Other);

    // Actual running game process owned by current user should match index 0.
    let game_pid = fake_proc.join("3000");
    write_fixture(
        &game_pid.join("cmdline"),
        format!("{}\0--fullscreen\0", game_bin.display()).as_bytes(),
    );
    symlink(&game_bin, game_pid.join("exe")).expect("symlink game");

    assert_eq!(
        index.search(&fake_proc, my_pid, my_uid, None),
        Focus::Game(0)
    );
    let game_two = tmp.path().join("Second.exe");
    let second_pid = fake_proc.join("3001");
    write_fixture(
        &second_pid.join("cmdline"),
        format!("{}\0", game_two.display()).as_bytes(),
    );
    symlink("/usr/bin/wine64-preloader", second_pid.join("exe")).unwrap();
    let index = ProcIndex::build(&[game_bin, game_two]);
    let current = |pid| index.search(&fake_proc, my_pid, my_uid, pid);
    assert_eq!(current(Some(3001)), Focus::Game(1));
    assert_eq!(current(Some(3000)), Focus::Game(0));
    assert_eq!(current(Some(my_pid)), Focus::PadRelay);
    assert_eq!(current(Some(2000)), Focus::Other);
    assert_eq!(current(None), Focus::Game(0));
    assert_eq!(current(Some(4123)), Focus::Other);
    assert_eq!(
        index.search(&fake_proc, my_pid, my_uid.wrapping_add(1), Some(3001)),
        Focus::Other
    );
}

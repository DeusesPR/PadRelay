//! Real terminal process checks. Only the CLI is run and all live controller
//! tests use a separate fixture process with the scripted SDL library.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

struct Home(TempDir);
impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn command(&self, args: &[&str]) -> Command {
        let dir = self.0.path();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_padrelay-cli"));
        cmd.current_dir(dir)
            .args(args)
            .env("HOME", dir)
            .env("APPDATA", dir)
            .env("XDG_CONFIG_HOME", dir)
            .env_remove("SteamGameId")
            .env_remove("SteamAppId")
            .env_remove("SteamVirtualGamepadInfo");
        cmd
    }
    fn run(&self, args: &[&str], script: &str, success: bool) -> Output {
        let mut p = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if !script.is_empty() {
            p.stdin
                .take()
                .unwrap()
                .write_all(script.as_bytes())
                .unwrap();
        }
        let o = p.wait_with_output().unwrap();
        assert_eq!(o.status.success(), success, "{args:?} {o:?}");
        o
    }
    fn cmd(&self, args: &[&str]) -> String {
        String::from_utf8(self.run(args, "", true).stdout).unwrap()
    }
    fn error(&self, args: &[&str]) -> String {
        String::from_utf8(self.run(args, "", false).stderr).unwrap()
    }
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.path().join(file)).unwrap()
    }
    fn write(&self, file: &str, data: &str) {
        fs::write(self.0.path().join(file), data).unwrap()
    }
    fn unsaved(&self) -> bool {
        !self
            .0
            .path()
            .join("PadRelay-Next/preferences.json")
            .exists()
    }
    fn simulate(&self, file: &str, script: &str) {
        self.run(
            &["simulate", "--profile", file, "--script", "-"],
            script,
            true,
        );
    }
}

#[test]
fn editor_terminal_and_offline_checks_share_controls_without_devices() {
    let h = Home::new();
    assert!(
        h.cmd(&["--version"])
            .starts_with(concat!("PadRelay ", env!("CARGO_PKG_VERSION")))
    );
    assert!(h.cmd(&["controls"]).contains("key-65"));
    assert!(h.cmd(&["--help"]).contains("padrelay-next run"));
    assert!(h.unsaved());
    h.cmd(&["map", "steam", "open-editor"]);
    h.cmd(&["map", "l4", "key-65", "--also", "mouse-left"]);
    h.cmd(&["switch", "On foot", "l5", "--hold-ms", "250"]);
    h.cmd(&["map", "l5", "b"]);
    h.cmd(&[
        "map", "r4", "x", "--set", "On foot", "--mode", "rapid", "--rate", "20",
    ]);
    h.cmd(&["axis", "left-trigger", "--soft", "20", "--threshold", "80"]);
    h.cmd(&["rumble", "87"]);
    h.cmd(&["export", "Trip.json"]);
    let exported = h.read("Trip.json");
    assert!(!exported.contains("executables"));
    assert!(!exported.contains("calibration"));
    assert!(!exported.contains("batteryAlert"));
    assert!(exported.contains("padrelay-layout-2"));
    h.cmd(&["export", "Earlier.json", "--earlier"]);
    assert!(h.read("Earlier.json").contains("padrelay-layout-1"));
    h.error(&["export", "Trip.json"]);
    assert_eq!(h.read("Trip.json"), exported);
    h.simulate(
        "Trip.json",
        "press guide
expect_action open-editor 1
release steam
press l4
expect_action key-65 1
expect_action mouse-left 1
release l4
press l5
advance 100
release l5
expect_btn b 1
advance 46
expect_btn b 0
press l5
advance 250
expect_set On foot
down r4
expect_axis rapid 20 20
expect_btn x 1
advance 25
expect_btn x 0
advance 25
expect_btn x 1
up r4
up l5
expect_set Base
",
    );
    h.cmd(&["reset"]);
    assert!(!h.cmd(&["show"]).contains("key-65"));
    let output = h.run(&["import", "Trip.json"], "", true);
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("press keys")
    );
    assert!(!h.cmd(&["show"]).contains("key-65"));
    h.cmd(&["import", "Trip.json", "--apply"]);
    assert!(h.cmd(&["show"]).contains("key-65"));
    assert_eq!(h.read("Trip.json"), exported);
}

#[test]
fn offline_preview_has_ordered_edges_and_four_independent_players() {
    let h = Home::new();
    let file = "Away from home.json";
    h.cmd(&[
        "map",
        "a",
        "key-65",
        "--also",
        "mouse-back",
        "--mode",
        "toggle",
        "--profile",
        file,
    ]);
    h.cmd(&["map", "b", "lt", "--profile", file]);
    let o = h.run(
        &["preview", "--profile", file, "--offline"],
        "down a\nup a\nplayer 4\ndown b\nup b\nplayer 1\nreset\nquit\n",
        true,
    );
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(!out.contains(file));
    let rows: Vec<Value> = out
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 8, "{out}");
    assert_eq!(
        rows[0],
        json!({"players":0,"player":1,"battery":-1,"pressed":[],"outputs":[],
        "set":"Base controls","axes":[0,0,0,0,0,0],"rapid":0,"count":0})
    );
    assert_eq!(rows[1]["pressed"], json!(["a"]));
    assert_eq!(rows[2]["pressed"], json!([]));
    assert_eq!(rows[1]["outputs"].as_array().unwrap().len(), 2);
    assert_eq!(rows[2]["outputs"], rows[1]["outputs"]);
    assert_eq!(rows[3]["player"], 4);
    assert_eq!(rows[3]["outputs"], json!([]));
    assert_eq!(rows[4]["outputs"], json!(["Xbox LT"]));
    assert_eq!(rows[5]["outputs"], json!([]));
    assert_eq!(rows[6]["outputs"], rows[1]["outputs"]);
    assert_eq!(rows[7]["outputs"], json!([]));
    assert!(h.unsaved());
}

#[test]
fn gyro_shortcuts_round_trip_and_invalid_edits_leave_profiles_intact() {
    let h = Home::new();
    let file = "shortcuts.json";
    let args = |s| {
        [
            "axis",
            "gyro",
            "--profile",
            file,
            "--target",
            "right-stick",
            "--activation",
            s,
        ]
    };
    h.cmd(&args("toggle:lt+rpad-touch"));
    h.cmd(&["validate", file]);
    assert!(h.read(file).contains("toggle:lt+rpad-touch"));
    h.cmd(&args("toggle:Steam+View+menu+qam"));
    assert!(h.read(file).contains("toggle:back+start+guide+quick"));
    h.cmd(&args("pause:mouse-right|key-65|l4"));
    let good = h.read(file);
    assert!(good.contains("pause:l4|mouse-right|key-65"));
    assert!(h.error(&args("lb|rb+x")).contains("either all or any"));
    assert!(
        h.error(&args("pause:lt+typo-trigger"))
            .contains("typo-trigger")
    );
    assert_eq!(h.read(file), good);
    h.cmd(&args("always"));
    assert!(!h.read(file).contains("activation"));
    let legacy = "profile.conf";
    h.write(legacy, "[general]\nname = Arcade\n");
    let mut args = args("toggle:lb");
    args[3] = legacy;
    assert!(h.error(&args).contains("JSON"));
    args[7] = "ls-right";
    assert!(h.error(&args).contains("D-pad"));
    assert_eq!(h.read(legacy), "[general]\nname = Arcade\n");
    assert!(h.unsaved());
}

#[test]
fn legacy_linux_edit_preserves_comments_and_never_exports_them() {
    let h = Home::new();
    let file = "profile.conf";
    h.write(file,"# Private path /home/pilot/secret/game\n[general]\nname = Racing\nrumble_scale = 83\n[buttons]\nsteam = b # my choice\nr4 = y\n[axis.left-stick]\ndeadzone = 8\n");
    h.cmd(&["map", "guide", "open-editor", "--profile", file]);
    h.cmd(&[
        "axis",
        "left-stick",
        "--target",
        "right-stick",
        "--profile",
        file,
    ]);
    h.cmd(&["switch", "Foot", "l5", "--profile", file]);
    h.cmd(&["map", "r4", "key-32", "--profile", file, "--set", "Foot"]);
    h.cmd(&["map", "l4", "x", "--profile", file, "--mode", "toggle"]);
    let text = h.read(file);
    assert!(
        text.contains("# my choice") && text.contains("r4 = y") && text.contains("deadzone = 8")
    );
    assert!(!text.contains("steam = b"));
    h.simulate(
        file,
        "press r4\nexpect_btn y 1\nrelease r4\ndown l5\ndown r4\nexpect_action key-32 1\n",
    );
    h.cmd(&["export", "My copy.json", "--profile", file]);
    let output = h.read("My copy.json");
    assert!(!output.contains("secret") && !output.contains("my choice"));
    assert!(output.contains("gameRumbleReduction") && output.contains("17"));
    h.cmd(&["validate", "My copy.json"]);
    h.simulate("My copy.json", "down l4\nup l4\nexpect_btn x 1\n");
    assert!(h.unsaved());
}

#[test]
fn configure_can_discard_undo_and_reject_a_stale_save() {
    let h = Home::new();
    let f = "testing.json";
    let args = ["configure", "--profile", f];
    h.run(&args, "map a b\n", true);
    assert!(!h.0.path().join(f).exists());
    h.run(
        &args,
        "switch \"Walk mode\" r5\nmap a x --set \"Walk mode\"\nmap a b\nundo\nsave\n",
        true,
    );
    h.simulate(
        f,
        "down a\nexpect_btn a 1\nup a\ndown r5\ndown a\nexpect_btn x 1",
    );
    let original = h.read(f);
    h.run(&args, "reset\nquit\n", true);
    assert_eq!(h.read(f), original);
    let mut session = h
        .command(&args)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(session.stderr.take().unwrap());
    let mut prompt = Vec::new();
    err.read_until(b'>', &mut prompt).unwrap();
    assert!(String::from_utf8_lossy(&prompt).contains("PadRelay>"));
    h.cmd(&["map", "r4", "y", "--profile", f]);
    let current = h.read(f);
    assert_ne!(current, original);
    session
        .stdin
        .take()
        .unwrap()
        .write_all(b"map a b\nsave\n")
        .unwrap();
    assert!(!session.wait().unwrap().success());
    assert_eq!(h.read(f), current);
    assert!(h.unsaved());
}

#[test]
fn refused_destinations_and_invalid_settings_never_replace_good_data() {
    let h = Home::new();
    h.cmd(&["map", "r4", "x"]);
    let file = "PadRelay-Next/preferences.json";
    let before = h.read(file);
    for args in [
        &["map", "l5", "x", "--game", "Missing"][..],
        &["map", "a", "x", "--also", "x"],
        &["map", "a", "x", "--also", "open-editor"],
        &["map", "a", "x", "--mode", "long", "--delay", "1"],
        &["map", "a", "x", "--mode", "rapid-toggle", "--rate", "26"],
        &["axis", "left-trigger", "--threshold", "65", "--soft", "70"],
        &["axis", "gyro", "--response", "incorrect"],
        &["switch", "Bad", "a", "--second", "a"],
        &["switch", "Bad", "x", "--hold-ms", "3001"],
        &["export", file],
        &["map", "r4", "y", "--profile", file],
        &["reset", "--profile", "standalone-profiles.json"],
        &["export", "PadRelay-Next/backups/fake.json"],
        &["run", "--max-players", "0"],
        &["run", "--max-players", "5"],
        &["run", "--offline"],
    ] {
        h.error(args);
    }
    assert_eq!(h.read(file), before);
    h.write("damaged.json", "{???");
    h.error(&["map", "a", "y", "--profile", "damaged.json"]);
    h.error(&["import", "damaged.json", "--apply"]);
    assert_eq!(h.read("damaged.json"), "{???");
    assert_eq!(h.read(file), before);
    h.write(
        "old.json",
        r#"{"format":"padrelay-layout-1","Title":"Test","Notes":["Keep this note"],"Profile":{}}"#,
    );
    h.error(&["map", "a", "y", "--profile", "old.json"]);
    assert!(h.read("old.json").contains("Keep this note"));
    h.error(&["import", "old.json", "--apply"]);
    assert_eq!(h.read(file), before);
    h.cmd(&["import", "old.json", "--apply", "--accept-warnings"]);
    assert_ne!(h.read(file), before);
}

#[test]
fn importing_a_game_requires_a_choice_and_never_exports_associations() {
    let h = Home::new();
    let file = "standalone-profiles.json";
    h.write(
        file,
        r#"{
        "default": {},
        "games": [{"title":"Local game","executable":"C:\\Game Library\\Secret\\Racer.exe",
          "bindings":{"l5":{"output":"x","mode":"held"}}}]
    }"#,
    );
    h.cmd(&["import", file]);
    let selected = h.run(&["import", file, "--index", "2"], "", true);
    let text = String::from_utf8(selected.stderr).unwrap();
    assert!(
        text.contains("L5  ·  X") && !text.contains("Racer.exe"),
        "{text}"
    );
    let compared = h.run(&["import", file, "--index", "2", "--changes"], "", true);
    let text = String::from_utf8(compared.stderr).unwrap();
    assert!(text.contains("L5  ·  Off  →  X"));
    assert!(!text.contains("A  ·") && !text.contains("Secret"));
    h.error(&["import", file, "--changes"]);
    h.error(&["import", file, "--apply", "--changes", "--index", "2"]);
    h.error(&["import", file, "--index", "8"]);
    h.error(&["import", file, "--apply"]);
    h.error(&["import", file, "--apply", "--index", "0"]);
    h.error(&["import", file, "--apply", "--index", "3"]);
    assert!(h.unsaved());
    h.cmd(&["import", file, "--apply", "--index", "2"]);
    h.cmd(&["export", "Copy.json"]);
    assert!(!h.read("Copy.json").contains("Racer.exe"));
    assert!(!h.read("PadRelay-Next/preferences.json").contains("Secret"));
    h.simulate("Copy.json", "down l5\nexpect_btn x 1");
}

#[cfg(unix)]
#[test]
fn reject_links_and_named_pipes_without_following_them() {
    use std::os::unix::fs::symlink;
    let h = Home::new();
    let dir = h.0.path();
    h.cmd(&["map", "a", "b", "--profile", "one.json"]);
    let bytes = h.read("one.json");
    symlink(dir.join("one.json"), dir.join("alias.json")).unwrap();
    h.error(&["reset", "--profile", "alias.json"]);
    fs::hard_link(dir.join("one.json"), dir.join("pair.json")).unwrap();
    h.error(&["map", "a", "x", "--profile", "pair.json"]);
    assert_eq!(h.read("one.json"), bytes);
    let fifo =
        std::ffi::CString::new(dir.join("pipe.conf").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: the name is a live, NUL-terminated path inside this temporary home.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    h.error(&["show", "--profile", "pipe.conf"]);
    h.error(&["map", "a", "y", "--profile", "pipe.conf"]);
    assert!(h.unsaved());
}

#[test]
fn launch_requires_a_child_program_and_an_argument_boundary() {
    let home = Home::new();
    for args in [
        &["launch"][..],
        &["launch", "game.exe"],
        &["launch", "--"],
        &["launch", "--", ""],
    ] {
        assert!(home.error(args).contains("launch -- PROGRAM"));
    }
    assert_eq!(
        home.cmd(&[
            "launch",
            "--",
            env!("CARGO_BIN_EXE_padrelay-cli"),
            "--version"
        ]),
        home.cmd(&["--version"])
    );
    assert!(!home.0.path().join("PadRelay-Next").exists());
}

#[test]
fn starter_presets_and_couch_actions_work_from_cli() {
    let h = Home::new();
    let list = h.cmd(&["preset", "list"]);
    for slug in ["couch-hybrid", "couch-toggle", "desktop", "xbox"] {
        assert!(list.contains(slug), "missing {slug} in:\n{list}");
    }
    assert!(h.unsaved());

    let preview = h.run(&["preset", "couch-toggle"], "", true);
    let stderr = String::from_utf8(preview.stderr).unwrap();
    assert!(stderr.contains("Mouse and keyboard"), "{stderr}");
    assert!(h.unsaved());

    h.cmd(&["preset", "couch-toggle", "--apply"]);
    let shown = h.cmd(&["show"]);
    #[cfg(windows)]
    let expected = [
        "Mouse and keyboard",
        "open-big-picture",
        "toggle-osk",
        "key-175",
    ];
    #[cfg(not(windows))]
    let expected = [
        "Mouse and keyboard",
        "open-big-picture",
        "key-176",
        "key-175",
    ];
    for needle in expected {
        assert!(shown.contains(needle), "missing {needle} in:\n{shown}");
    }

    h.cmd(&["export", "Couch.json"]);
    h.simulate(
        "Couch.json",
        "press a
expect_btn a 1
release a
press quick
expect_set Mouse and keyboard
press r4
expect_action key-175 1
release r4
press guide
expect_action open-big-picture 1
release guide
release quick
press quick
expect_set Base
",
    );

    // Replacing saved controls keeps a dated copy of the old ones.
    let copies = || {
        fs::read_dir(h.0.path().join("PadRelay-Next/backups"))
            .unwrap()
            .flatten()
            .filter(|f| f.file_name() != "current.bak")
            .count()
    };
    assert_eq!(copies(), 0);
    h.cmd(&["preset", "desktop", "--apply"]);
    assert_eq!(copies(), 1);

    let custom = "custom-couch.json";
    h.cmd(&["map", "l4", "key-91", "--profile", custom]);
    h.cmd(&["map", "r4", "key-175", "--profile", custom]);
    h.cmd(&["map", "l5", "toggle-osk", "--profile", custom]);
    h.cmd(&["map", "r5", "open-big-picture", "--profile", custom]);
    h.error(&[
        "map",
        "l5",
        "toggle-osk",
        "--mode",
        "toggle",
        "--profile",
        custom,
    ]);
    h.error(&[
        "map",
        "r5",
        "open-big-picture",
        "--mode",
        "rapid",
        "--profile",
        custom,
    ]);

    // Applying a starter preset or importing a layout preserves existing analog tuning.
    let prefs_path = h.0.path().join("PadRelay-Next/preferences.json");
    let mut prefs: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&prefs_path).unwrap()).unwrap();
    prefs["default"]["tuning"]["deadzone"] = serde_json::json!(27);
    prefs["default"]["tuning"]["gyro"] = serde_json::json!(155);
    prefs["default"]["tuning"]["invert_y"] = serde_json::json!(true);
    prefs["default"]["tuning"]["pads"] = serde_json::json!(true);
    let expected_tuning = prefs["default"]["tuning"].clone();
    std::fs::write(&prefs_path, serde_json::to_vec_pretty(&prefs).unwrap()).unwrap();

    h.cmd(&["preset", "couch-hybrid", "--apply"]);
    let after_preset: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&prefs_path).unwrap()).unwrap();
    assert_eq!(after_preset["default"]["tuning"], expected_tuning);

    h.cmd(&["import", custom, "--apply"]);
    let after_import: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&prefs_path).unwrap()).unwrap();
    assert_eq!(after_import["default"]["tuning"], expected_tuning);
}

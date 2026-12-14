use std::path::PathBuf;

use serde_json::{Value, json};

use super::schema::{MAX_CONF_BYTES, WireLayout};
use super::{linux, linux_games, windows};

fn parse_staged(bytes: &[u8]) -> WireLayout {
    serde_json::from_slice(bytes).expect("staged json must deserialize as WireLayout")
}

// ---------------------------------------------------------------------------
// Windows standalone-profiles.json tests
// ---------------------------------------------------------------------------

#[test]
fn windows_decodes_default_and_games_and_strips_private_metadata() {
    let custom_sound = "a".repeat(64);
    let doc = json!({
        "batteryAlert": 20,
        "calibration": [
            {
                "sticks": [{"x": 0.05, "y": -0.02}, {"x": 0.0, "y": 0.0}],
                "triggers": [{"min": 2, "max": 98}, {"min": 0, "max": 100}],
                "gyro": {"x": 0.01, "y": 0.0, "z": 0.0}
            },
            {}, {}, {}
        ],
        "unknownDeviceNote": "local-only",
        "default": {
            "gameRumbleReduction": 25,
            "bindings": {
                "a": {"output": "b", "mode": "held"},
                "l4": {"output": "key-32", "also": "mouse-left", "mode": "rapid-held", "rate": 15},
                "r4": {"output": "x", "mode": "long", "delayMs": 400},
                "quick": {"output": "open-editor", "mode": "held"},
                "r5": {"output": "", "mode": "held", "rate": 10}
            },
            "axes": {
                "left-stick": {
                    "target": "left-stick",
                    "deadzone": 12,
                    "sensitivity": 110,
                    "curve": "precision",
                    "invertY": true,
                    "threshold": 70
                },
                "left-trigger": {
                    "target": "left-trigger",
                    "deadzone": 5,
                    "sensitivity": 100,
                    "curve": "linear",
                    "threshold": 80,
                    "soft": 20
                },
                "gyro": {
                    "target": "mouse",
                    "deadzone": 4,
                    "sensitivity": 150,
                    "curve": "linear",
                    "activation": "lt"
                }
            },
            "sets": [
                {
                    "name": "Aim",
                    "hold": "lt",
                    "second": "lg-touch",
                    "toggle": true,
                    "holdMs": 250,
                    "vibration": 52,
                    "pulseMs": 60,
                    "notice": 1,
                    "onSound": "chime",
                    "offSound": custom_sound,
                    "bindings": {
                        "x": {"output": "wheel-up", "mode": "press-release"}
                    }
                }
            ]
        },
        "games": [
            {
                "title": "  Elden Ring  ",
                "executable": "C:\\Games\\EldenRing\\eldenring.exe",
                "aliases": ["C:/Games/EldenRing/start_protected_game.exe"],
                "bindings": {
                    "b": {"output": "a", "mode": "toggle"}
                }
            },
            {
                "executable": "D:\\SteamLibrary\\steamapps\\common\\Hades\\Hades.exe",
                "bindings": {}
            }
        ]
    });

    let bytes = serde_json::to_vec(&doc).unwrap();
    let migrated = windows(&bytes).expect("valid standalone-profiles.json should decode");
    assert_eq!(migrated.len(), 3);
    for item in &migrated {
        crate::layout::Layout::decode_exchange(&item.json)
            .expect("earlier profiles must open in the Rust editor");
    }

    // 1. Default profile
    let def = &migrated[0];
    assert_eq!(def.name, "Default profile");
    assert!(def.executables.is_empty());
    assert!(def.warnings.iter().any(|w| w.contains("calibration")));
    assert!(def.warnings.iter().any(|w| w.contains("battery")));
    assert!(def.warnings.iter().any(|w| w.contains("unknownDeviceNote")));
    assert!(def.warnings.iter().any(|w| w.contains("custom sound")));

    let def_raw: Value = serde_json::from_slice(&def.json).unwrap();
    assert_eq!(def_raw["format"], "padrelay-layout-1");
    assert_eq!(def_raw["Title"], "Default profile");
    assert!(def_raw["Profile"].get("executable").is_none());
    assert!(def_raw["Profile"].get("aliases").is_none());
    assert!(def_raw["Profile"].get("title").is_none());
    assert!(def_raw.get("calibration").is_none());

    let def_wire = parse_staged(&def.json);
    assert_eq!(def_wire.profile.game_rumble_reduction, Some(25));
    let axes = def_wire.profile.axes.as_ref().unwrap();
    // Legacy unused threshold on stick is dropped.
    assert_eq!(axes["left-stick"].threshold, 0);
    assert_eq!(axes["left-trigger"].threshold, 80);
    assert_eq!(axes["left-trigger"].soft, 20);
    assert_eq!(axes["gyro"].activation.as_deref(), Some("lt"));

    // 2. Game 1 (with title and alias)
    let g1 = &migrated[1];
    assert_eq!(g1.name, "Elden Ring");
    assert_eq!(
        g1.executables,
        vec![
            PathBuf::from(r"C:\Games\EldenRing\eldenring.exe"),
            PathBuf::from(r"C:\Games\EldenRing\start_protected_game.exe"),
        ]
    );
    let g1_raw: Value = serde_json::from_slice(&g1.json).unwrap();
    assert_eq!(g1_raw["Title"], "Elden Ring");
    assert!(g1_raw["Profile"].get("executable").is_none());
    assert!(g1_raw["Profile"].get("aliases").is_none());
    assert!(g1_raw["Profile"].get("title").is_none());
    let _ = parse_staged(&g1.json);

    // 3. Game 2 (title derived from executable basename)
    let g2 = &migrated[2];
    assert_eq!(g2.name, "Hades.exe");
    assert_eq!(
        g2.executables,
        vec![PathBuf::from(
            r"D:\SteamLibrary\steamapps\common\Hades\Hades.exe"
        )]
    );
}

#[test]
fn windows_zero_calibration_emits_no_warning() {
    let doc = json!({
        "batteryAlert": 0,
        "calibration": [
            {"sticks": [{"x": 0, "y": 0}, {"x": 0, "y": 0}], "triggers": [{"min": 0, "max": 100}, {"min": 0, "max": 0}], "gyro": {"x": 0, "y": 0, "z": 0}},
            {}, {}, {}
        ],
        "default": {}
    });
    let migrated = windows(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(migrated.len(), 1);
    assert!(migrated[0].warnings.is_empty());
}

#[test]
fn windows_rejects_traversal_ads_unc_duplicates_and_bad_inputs() {
    // Missing default (e.g. a shared layout instead of standalone-profiles.json)
    let layout = json!({"format": "padrelay-layout-1", "Profile": {}});
    assert!(windows(&serde_json::to_vec(&layout).unwrap()).is_err());

    // Path traversal
    let traversal = json!({
        "default": {},
        "games": [{"executable": "C:\\Games\\..\\Windows\\cmd.exe"}]
    });
    assert!(windows(&serde_json::to_vec(&traversal).unwrap()).is_err());

    // NTFS ADS
    let ads = json!({
        "default": {},
        "games": [{"executable": "C:\\Games\\game.exe:hidden"}]
    });
    assert!(windows(&serde_json::to_vec(&ads).unwrap()).is_err());

    // Device namespace
    let dev = json!({
        "default": {},
        "games": [{"executable": "\\\\?\\C:\\Games\\game.exe"}]
    });
    assert!(windows(&serde_json::to_vec(&dev).unwrap()).is_err());

    // Duplicate executable across games (case-insensitive)
    let dup = json!({
        "default": {},
        "games": [
            {"executable": "C:\\Games\\Foo\\Game.exe"},
            {"executable": "c:/games/foo/game.EXE"}
        ]
    });
    assert!(windows(&serde_json::to_vec(&dup).unwrap()).is_err());

    // Default with executable
    let def_exe = json!({
        "default": {"executable": "C:\\Games\\game.exe"}
    });
    assert!(windows(&serde_json::to_vec(&def_exe).unwrap()).is_err());

    // Invalid open-editor with mode != held
    let bad_editor = json!({
        "default": {
            "bindings": {
                "quick": {"output": "open-editor", "mode": "toggle"}
            }
        }
    });
    assert!(windows(&serde_json::to_vec(&bad_editor).unwrap()).is_err());

    // NUL byte
    assert!(windows(b"{\"default\":{}}\0").is_err());

    // Deep nesting
    let deep = format!("{}{}", "[".repeat(40), "]".repeat(40));
    assert!(windows(deep.as_bytes()).is_err());
}

// ---------------------------------------------------------------------------
// Linux *.conf tests
// ---------------------------------------------------------------------------

#[test]
fn linux_decodes_full_conf_with_all_modes_axes_desktop_and_sets() {
    let conf = r#"
# PadRelay for Linux profile
# Profile path: /home/secretuser/.config/padrelay/games/secret.conf

[general]
name = Shooter Preset
rumble_scale = 85

[buttons]
a = b
b = x+key-32,rapid,18
x = mouse-left,rapid-toggle,12
y = mouse-right,toggle
lb = key-160,tap,180
rb = key-162,long-press,450
l4 = wheel-up,double,300
r4 = wheel-down,start
l5 = key-65,release
r5 = key-66,edges
quick = open-editor
view = back,mode=held
menu = start,also=key-13
lpad-up = none

[axis.left-stick]
target = d-pad
deadzone = 25
sensitivity = 120
curve = aggressive
threshold = 75

[axis.right-stick]
target = mouse
deadzone = 8
sensitivity = 180
curve = precision
invert_x = true
invert_y = false

[axis.left-trigger]
target = left-trigger
deadzone = 5
threshold = 80
soft_threshold = 20

[axis.right-trigger]
target = right-trigger
deadzone = 5
threshold = 70
soft = 15

[axis.left-pad]
target = d-pad
deadzone = 20

[axis.right-pad]
target = click-d-pad
deadzone = 15

[axis.gyro]
target = mouse
deadzone = 3
sensitivity = 160
curve = linear
activation = always

[set.Aim]
trigger = lt
second = lg-touch
toggle = true
hold_ms = 200
a = mouse-left
b = none

[set.aim.axis.gyro]
target = mouse
sensitivity = 90
activation = rpad-touch

[set.base]
trigger = r4
a = y
"#;

    let res = linux(conf.as_bytes()).expect("full linux .conf should decode");
    crate::layout::Layout::decode_exchange(&res.json)
        .expect("legacy Linux profile opens in the Rust editor");
    assert_eq!(res.name, "Shooter Preset");
    assert!(res.executables.is_empty());

    // Personal comment path must never leak into JSON.
    let json_text = std::str::from_utf8(&res.json).unwrap();
    assert!(!json_text.contains("secretuser"));
    assert!(!json_text.contains("Profile path"));

    // Warnings for non-silent adjustments:
    // Linux rumble_scale survives exactly in the Next format.
    assert!(!res.warnings.iter().any(|w| w.contains("Rumble strength")));
    // Directional threshold on left-stick
    assert!(
        res.warnings
            .iter()
            .any(|w| w.contains("directional threshold"))
    );
    // [set.base] renamed to Base layer
    assert!(res.warnings.iter().any(|w| w.contains("Base layer")));

    let wire = parse_staged(&res.json);
    assert_eq!(wire.format, "padrelay-layout-2");
    assert_eq!(wire.title.as_deref(), Some("Shooter Preset"));
    assert_eq!(wire.profile.game_rumble_reduction, Some(15));

    let bindings = wire.profile.bindings.as_ref().unwrap();
    assert_eq!(bindings["a"].output, "b");
    assert_eq!(bindings["b"].output, "x");
    assert_eq!(bindings["b"].also.as_deref(), Some("key-32"));
    assert_eq!(bindings["b"].mode, "rapid-held");
    assert_eq!(bindings["b"].rate, Some(18));
    assert_eq!(bindings["x"].mode, "rapid-toggle");
    assert_eq!(bindings["x"].rate, Some(12));
    assert_eq!(bindings["y"].mode, "toggle");
    assert_eq!(bindings["lb"].mode, "tap");
    assert_eq!(bindings["lb"].delay_ms, Some(180));
    assert_eq!(bindings["rb"].mode, "long");
    assert_eq!(bindings["rb"].delay_ms, Some(450));
    assert_eq!(bindings["l4"].mode, "double");
    assert_eq!(bindings["l4"].delay_ms, Some(300));
    assert_eq!(bindings["r4"].mode, "press");
    assert_eq!(bindings["l5"].mode, "release");
    assert_eq!(bindings["r5"].mode, "press-release");
    assert_eq!(bindings["quick"].output, "open-editor");
    assert_eq!(bindings["quick"].mode, "held");
    assert_eq!(bindings["start"].also.as_deref(), Some("key-13"));
    // Explicit lpad-up = none preserved while left-pad is d-pad
    assert_eq!(bindings["lpad-up"].output, "");
    // Left stick is d-pad, so Linux ls-* defaults are preserved explicitly
    assert_eq!(bindings["ls-up"].output, "up");
    assert_eq!(bindings["ls-right"].output, "right");

    let axes = wire.profile.axes.as_ref().unwrap();
    assert_eq!(axes["left-stick"].target, "d-pad");
    assert_eq!(axes["left-stick"].threshold, 0);
    assert_eq!(axes["right-stick"].target, "mouse");
    assert!(axes["right-stick"].invert_x);
    assert_eq!(axes["left-trigger"].threshold, 80);
    assert_eq!(axes["left-trigger"].soft, 20);
    assert_eq!(axes["right-pad"].target, "click-d-pad");
    assert_eq!(axes["gyro"].activation, None);

    let sets = wire.profile.sets.as_ref().unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].name, "Aim");
    assert_eq!(sets[0].hold, "lt");
    assert_eq!(sets[0].second.as_deref(), Some("lg-touch"));
    assert_eq!(sets[0].toggle, Some(true));
    assert_eq!(sets[0].hold_ms, Some(200));
    assert_eq!(
        sets[0].axes.as_ref().unwrap()["gyro"].activation.as_deref(),
        Some("rpad-touch")
    );
    assert_eq!(sets[1].name, "Base layer");
}

#[test]
fn linux_explains_the_new_precedence_for_overlapping_momentary_switches() {
    let pair = "[set.Pair]\ntrigger = l4\nsecond = r4\n";
    for (trigger, options, warn) in [
        ("r4", "", true),
        ("l4", "", true),
        ("l4", "toggle = true", false),
        ("l4", "hold_ms = 250", false),
        ("l5", "", false),
    ] {
        let single = format!("[set.Single]\ntrigger = {trigger}\n{options}\n");
        for text in [format!("{pair}{single}"), format!("{single}{pair}")] {
            let import = linux(text.as_bytes()).unwrap();
            assert_eq!(
                import.warnings.iter().any(|w| w.contains("pair priority")),
                warn,
                "{text}"
            );
        }
    }
}

#[test]
fn linux_rejects_invalid_conf_inputs() {
    // Empty / no sections
    assert!(linux(b"# just a comment\n").is_err());

    // Key outside section
    assert!(linux(b"name = bad\n[general]\n").is_err());

    // Out-of-range rumble_scale (no silent clamping)
    assert!(linux(b"[general]\nrumble_scale = 150\n").is_err());

    // Out-of-range rapid rate
    assert!(linux(b"[buttons]\na = b,rapid,99\n").is_err());

    // Duplicate set trigger mask
    let dup_set = b"[set.one]\ntrigger = l5\n[set.two]\ntrigger = l5\n";
    assert!(linux(dup_set).is_err());

    // Non-activatable trigger (directional stick)
    let bad_trig = b"[set.one]\ntrigger = ls-up\n";
    assert!(linux(bad_trig).is_err());

    // Oversized buffer
    let huge = vec![b'a'; MAX_CONF_BYTES + 1];
    assert!(linux(&huge).is_err());

    // NUL byte
    assert!(linux(b"[general]\nname = ok\0\n").is_err());
}

// ---------------------------------------------------------------------------
// Linux games.json tests
// ---------------------------------------------------------------------------

#[test]
fn linux_games_decodes_plausible_exes_and_never_uses_other_fields() {
    let doc = json!({
        "version": 1,
        "games": {
            "celeste": {
                "id": "celeste",
                "name": "Celeste",
                "source": "steam",
                "steam_appid": "504230",
                "exe_path": "/home/player/Games/Celeste/Celeste.bin.x86_64",
                "install_dir": "/home/player/Games/Celeste",
                "exe_names": ["Celeste.bin.x86_64"]
            },
            "elden-ring": {
                "id": "elden-ring",
                "name": "ELDEN RING",
                "source": "steam",
                "exe_path": "/home/player/.local/share/Steam/steamapps/common/ELDEN RING/Game/eldenring.exe",
                "install_dir": "/home/player/.local/share/Steam/steamapps/common/ELDEN RING",
                "exe_names": ["eldenring.exe"]
            },
            "wine-z": {
                "name": "Wine Z Game",
                "exe_path": "Z:\\home\\player\\Games\\FOO\\foo.exe"
            },
            "steam-no-exe": {
                "name": "No Exe Path",
                "install_dir": "/home/player/Games/NoExe",
                "exe_names": ["game.exe", "/home/player/Games/NoExe/game.exe"]
            },
            "wine-c-virtual": {
                "name": "Virtual C",
                "exe_path": "C:\\Program Files\\Game\\game.exe"
            },
            "wrapper-entry": {
                "name": "Wrapper",
                "exe_path": "/usr/bin/proton"
            },
            "helper-entry": {
                "name": "Helper",
                "exe_path": "/home/player/prefix/drive_c/windows/explorer.exe"
            },
            "library-entry": {
                "name": "Shared Lib",
                "exe_path": "/home/player/Games/Foo/libfoo.so.1"
            }
        }
    });

    let entries = linux_games(&serde_json::to_vec(&doc).unwrap()).expect("valid games.json");
    assert_eq!(entries.len(), 8);

    let find = |id: &str| {
        entries
            .iter()
            .find(|(gid, _, _)| gid == id)
            .expect("entry present")
    };

    assert_eq!(
        find("celeste"),
        &(
            "celeste".to_string(),
            "Celeste".to_string(),
            vec![PathBuf::from(
                "/home/player/Games/Celeste/Celeste.bin.x86_64"
            )]
        )
    );
    assert_eq!(
        find("elden-ring").2,
        vec![PathBuf::from(
            "/home/player/.local/share/Steam/steamapps/common/ELDEN RING/Game/eldenring.exe"
        )]
    );
    assert_eq!(
        find("wine-z").2,
        vec![PathBuf::from("/home/player/Games/FOO/foo.exe")]
    );
    // Must NOT synthesize paths from install_dir or exe_names!
    assert!(find("steam-no-exe").2.is_empty());
    // Unresolvable/non-plausible entries yield empty vec
    assert!(find("wine-c-virtual").2.is_empty());
    assert!(find("wrapper-entry").2.is_empty());
    assert!(find("helper-entry").2.is_empty());
    assert!(find("library-entry").2.is_empty());
}

#[test]
fn linux_games_rejects_traversal_unsafe_ids_and_bad_versions() {
    let bad_id = json!({
        "version": 1,
        "games": {
            "../escape": {"name": "Evil"}
        }
    });
    assert!(linux_games(&serde_json::to_vec(&bad_id).unwrap()).is_err());

    let default_id = json!({
        "version": 1,
        "games": {
            "default": {"name": "Default"}
        }
    });
    assert!(linux_games(&serde_json::to_vec(&default_id).unwrap()).is_err());

    let exe_traversal = json!({
        "version": 1,
        "games": {
            "ok-id": {
                "name": "Traversal",
                "exe_path": "/home/player/Games/../secret/game.exe"
            }
        }
    });
    assert!(linux_games(&serde_json::to_vec(&exe_traversal).unwrap()).is_err());

    let bad_version = json!({
        "version": 2,
        "games": {}
    });
    assert!(linux_games(&serde_json::to_vec(&bad_version).unwrap()).is_err());

    let mismatched_id = json!({
        "version": 1,
        "games": {
            "game-a": {"id": "game-b", "name": "Mismatch"}
        }
    });
    assert!(linux_games(&serde_json::to_vec(&mismatched_id).unwrap()).is_err());
}

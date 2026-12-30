use super::*;
use crate::engine::{Binding, Mode};
use serde_json::json;
use std::fs;

#[test]
fn favorite_survives_restart_and_keeps_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let item = Proposal::copy("Skyrim", &preset_by_name("desktop").unwrap().layout);
    let copy = save_copy(&store, "My setup", &item, false).unwrap();
    let favorite = save_favorite(&store, "My setup", &item, false).unwrap();
    assert_ne!(favorite, copy);
    assert!(save_favorite(&store, "My setup", &item, false).is_err());
    assert!(save_favorite(&store, "../bad", &item, false).is_err());
    drop(store);

    let store = Store::open(dir.path()).unwrap();
    let files = list_favorites(dir.path()).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].title, "My setup");
    assert_eq!(from_file(&files[0].path).unwrap()[0].layout, item.layout);
    files[0].remove(&store).unwrap();
    assert!(list_favorites(dir.path()).unwrap().is_empty());
    assert_eq!(list_copies(dir.path()).unwrap()[0].path, copy);
    assert_eq!(from_file(&copy).unwrap()[0].layout, item.layout);
}

#[test]
fn named_copy_can_move_to_another_machine_without_source_paths() {
    let local = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let store = Store::open(local.path()).unwrap();
    let peer = Store::open(dest.path()).unwrap();
    let mut layout = Layout::default();
    let n = layout.add_layer("Flight", 4, true, 220).unwrap();
    let wav = feedback::write_pcm(16000, 1, &[200, -100, 50, 100]);
    let id = feedback::sound_id(&wav);
    store
        .install_sound(&id, &wav, Some("private-title.wav"))
        .unwrap();
    layout
        .set_cue(
            n,
            feedback::Cue {
                on_sound: id.clone(),
                ..Default::default()
            },
        )
        .unwrap();
    layout.set_digital(
        n,
        15,
        Binding {
            output: 3,
            mode: Mode::Rapid,
            rate: 19,
            ..Default::default()
        },
    );
    let original = Proposal::copy("A private game title", &layout);
    let path = save_copy(&store, "Night flight", &original, true).unwrap();
    let copies = list_copies(local.path()).unwrap();
    assert_eq!(copies.len(), 1);
    let data = fs::read_to_string(&path).unwrap();
    for private in [
        "private-title.wav",
        "A private game title",
        "calibration",
        "executables",
        "batteryAlert",
    ] {
        assert!(!data.contains(private));
    }
    let selected = from_file(&copies[0].path).unwrap().pop().unwrap();
    assert_eq!(selected.attachments(), 1);
    assert_eq!(selected.title, "Night flight");
    assert!(!peer.sounds_dir().exists());
    let plain = save_copy(&peer, "No audio", &selected, false).unwrap();
    let bundle = save_copy(&peer, "Keep audio", &selected, true).unwrap();
    let without = from_file(&plain).unwrap().pop().unwrap();
    let with = from_file(&bundle).unwrap().pop().unwrap();
    assert_eq!(without.attachments(), 0);
    assert_eq!(without.layout.cue(n).unwrap().on_sound, "chime");
    assert_eq!(with.attachments(), 1);
    assert_eq!(with.layout, layout);
    assert!(!peer.sounds_dir().exists());
    assert!(!peer.directory().join("preferences.json").exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), data);
    let silent = selected.install(&peer, false).unwrap();
    assert!(!peer.sounds_dir().exists());
    assert_eq!(silent.cue(n).unwrap().on_sound, "chime");
    assert_eq!(selected.install(&peer, true).unwrap(), layout);
    assert_eq!(
        feedback::read_stored_wav(&peer.sounds_dir(), &id).unwrap(),
        wav
    );
    assert!(!peer.directory().join("preferences.json").exists());
    assert!(save_copy(&store, "Night flight", &original, true).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), data);
    let safe = local.path().join("Public.json");
    selected.export(&store, &safe, false).unwrap();
    assert!(!fs::read_to_string(&safe).unwrap().contains(&id));
    assert!(copies[0].remove(&peer).is_err());
    copies[0].remove(&store).unwrap();
    assert!(list_copies(local.path()).unwrap().is_empty());
}

#[test]
fn a_layout_name_cannot_escape_or_replace_settings() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).unwrap();
    let item = Proposal::copy("Aim", &Layout::default());
    for title in [
        "",
        " ",
        "../Profile",
        "a/b",
        r"a\b",
        "..",
        "x:y",
        "NUL",
        "preferences",
        "games",
        "padrelay-next-updates",
        "hide\u{202e}txt",
    ] {
        assert!(
            save_copy(&store, title, &item, true).is_err(),
            "accepted {title}"
        );
    }
    for blocked in [
        "backups/example.json",
        "sounds/other.json",
        "padrelay-next-updates.json",
        "preferences.json",
    ] {
        assert!(
            item.export(&store, &root.path().join(blocked), false)
                .is_err()
        );
    }
}

#[test]
fn bulk_import_does_not_replace_default_or_a_known_game_or_read_unrelated_files() {
    let base = tempfile::tempdir().unwrap();
    let old = base.path().join("padrelay");
    let current = base.path().join("PadRelay-Next");
    let store = Store::open(&current).unwrap();
    let games = old.join("games");
    fs::create_dir_all(&games).unwrap();
    let a = base.path().join("one.exe");
    let b = base.path().join("two.exe");
    fs::write(&a, b"").unwrap();
    fs::write(&b, b"").unwrap();
    let conf = "[buttons]\na = x\nb = key-65+mouse-left,rapid,19\n";
    fs::write(old.join("profile.conf"), conf).unwrap();
    for id in ["first", "second", "other"] {
        fs::write(games.join(format!("{id}.conf")), conf).unwrap();
    }
    let index = json!({"version":1,"games":{
        "first":{"name":"First","exe_path":a},
        "second":{"name":"default profile","exe_path":b},
        "other":{"name":"Removed","exe_path":base.path().join("gone.exe")},
        "bad":{"name":"No file"}
    }});
    let mut library = Library::default();
    library.add("Existing", a.clone(), None).unwrap();
    fs::write(old.join("games.json"), serde_json::to_vec(&index).unwrap()).unwrap();
    let items = earlier_profiles(base.path()).unwrap();
    assert_eq!(items.len(), 4);
    assert!(
        items[0]
            .warnings
            .iter()
            .any(|n| n.contains("could not be read"))
    );
    #[cfg(windows)]
    let items = {
        // Windows drive letters in a Linux index are ambiguous Wine paths.
        // Reuse the mappings individually, but never guess an association.
        assert_eq!(plan_games(&library, &items, &store).unwrap().added, 0);
        assert!(items.iter().all(|p| p.layout.uses_desktop()));
        let data = base.path().join("PadRelay/data");
        fs::create_dir_all(&data).unwrap();
        let bindings = json!({"a":{"output":"x","mode":"held"},
            "b":{"output":"key-65","also":"mouse-left","mode":"rapid-held","rate":19}});
        let win = json!({"default":{}, "games":[
            {"title":"First","executable":a,"bindings":bindings},
            {"title":"default profile","executable":b,"bindings":bindings},
            {"title":"Removed","executable":base.path().join("gone.exe"),"bindings":bindings}]});
        fs::write(
            data.join("standalone-profiles.json"),
            serde_json::to_vec(&win).unwrap(),
        )
        .unwrap();
        earlier_profiles(base.path()).unwrap()
    };
    let change = plan_games(&library, &items, &store).unwrap();
    assert!(change.desktop);
    assert_eq!(change.added, 1);
    assert_eq!(change.skipped, 2);
    assert_eq!(change.draft.default, library.default);
    assert_eq!(change.draft.games[0], library.games[0]);
    assert_eq!(change.draft.find(&b), Some(2));
    // The profile menus already use that name for something else.
    assert_eq!(change.draft.title(2), "default profile (2)");
    assert_eq!(
        change.draft.profile(2).unwrap().layout.digital(0, 1).rate,
        19
    );
    assert_eq!(library.games.len(), 1);
    assert_eq!(fs::read_to_string(old.join("profile.conf")).unwrap(), conf);
    assert!(!current.exists());
}

#[test]
fn windows_games_from_another_os_can_be_tried_without_reading_their_paths() {
    let base = tempfile::tempdir().unwrap();
    let path = base.path().join("standalone-profiles.json");
    let data = json!({"default":{},"games":[{
        "title":"Local","executable":"C:\\Private\\Sample.exe",
        "bindings":{"x":{"output":"open-editor","mode":"held"}}
    }]});
    fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
    let incoming = from_file(&path).unwrap();
    assert_eq!(incoming.len(), 2);
    let store = Store::open(base.path()).unwrap();
    let export = base.path().join("Public.json");
    incoming[1].export(&store, &export, false).unwrap();
    let wire = fs::read_to_string(export).unwrap();
    assert!(!wire.contains("Sample") && !wire.contains("Private") && !wire.contains("Local"));
    assert!(wire.contains("open-editor"));
    assert!(Layout::load(&path).is_err());
}

#[test]
fn windows_steam_layout_previews_notes_without_reexporting_source() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Steam copy.json");
    let path = dir.path().join("Shared.json");
    let source = STANDARD.encode(b"original source contains a private path");
    let layout = json!({
        "format":"padrelay-layout-1", "Title":"Flight",
        "Notes":["Skipped a Steam action\nReview X.", "A\u{202e}B"],
        "SteamVDF":source,
        "Profile":{"bindings":{"a":{"output":"x","mode":"held","rate":10}}}
    });
    fs::write(&file, layout.to_string()).unwrap();
    let proposal = from_file(&file).unwrap().pop().unwrap();
    assert_eq!(proposal.layout.digital(0, 0).output, 3);
    assert!(proposal.warnings.iter().any(|s| s.contains("Review X.")));
    assert!(proposal.warnings.iter().any(|s| s.contains("Steam source")));
    assert!(
        proposal
            .warnings
            .iter()
            .all(|s| !s.contains(['\n', '\u{202e}']))
    );
    proposal.layout.save(&path).unwrap();
    let exported = fs::read_to_string(&path).unwrap();
    for private in ["Review X.", "SteamVDF", &source, "original source"] {
        assert!(!exported.contains(private));
    }
    assert_eq!(Layout::load(&path).unwrap(), proposal.layout);
    for bad in [
        json!({"Notes":vec!["note";129]}),
        json!({"Notes":["x".repeat(513)]}),
        json!({"Notes":["bad\0note"]}),
        json!({"SteamVDF":"not base64"}),
        json!({"SteamVDF":STANDARD.encode(vec![0;4*1024*1024+1])}),
    ] {
        let mut bad_file = layout.clone();
        for (key, value) in bad.as_object().unwrap() {
            bad_file[key] = value.clone();
        }
        assert!(Layout::decode_exchange(&serde_json::to_vec(&bad_file).unwrap()).is_err());
    }
}

#[test]
fn linux_angles_and_curves_survive_migration_and_sharing_with_next() {
    use crate::{input::Frame, runtime::Mapper};
    // Reference outputs from the Linux 0.3.0 C++ MappingEngine. Small
    // differences of one axis count are allowed for signed endpoint rounding.
    let cases = [
        ("linear", (12634, 3790), 13058, 109),
        ("precision", (6101, 1830), 6255, 56),
        ("aggressive", (17372, 5211), 18019, 147),
    ];
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let file = dir.path().join("pad.conf");
    for (curve, (x, y), horizontal, trigger) in cases {
        fs::write(&file,format!("[axis.left-stick]\ndeadzone=20\ncurve={curve}\n[axis.left-trigger]\ndeadzone=5\ncurve={curve}\n[axis.right-pad]\ntarget=d-pad\nthreshold=42\n")).unwrap();
        let profile = from_file(&file).unwrap().remove(0);
        assert!(profile.layout.has_radial());
        assert_eq!(profile.layout.axis(0, 5).threshold, 42);
        let shared = dir.path().join(format!("{curve}.json"));
        let compatible = dir.path().join(format!("{curve}-earlier.json"));
        profile.export(&store, &shared, false).unwrap();
        profile
            .export_for_earlier_versions(&store, &compatible, false)
            .unwrap();
        let text = fs::read_to_string(&compatible).unwrap();
        assert!(text.contains("padrelay-layout-1") && !text.contains("radial"));
        let earlier = Layout::load(&compatible).unwrap();
        assert!(!earlier.has_radial());
        assert_eq!(earlier.axis(0, 5).deadzone, 42);
        let exact = Layout::load(&shared).unwrap();
        assert!(exact.has_radial());
        assert_eq!(exact.axis(0, 5).threshold, 42);
        let mut mapper = Mapper::from_layout(&exact);
        let raw = [
            (16384, 4915),
            (32767, 32767),
            (17000, 0),
            (-16384, -4915),
            (-32768, -32768),
            (3710, 3823),
        ];
        let expected = [
            (x, y),
            (23170, 23170),
            (horizontal, 0),
            (-x, -y),
            (-23170, -23170),
            (0, 0),
        ];
        for (i, ((a, b), (left_x, left_y))) in raw.into_iter().zip(expected).enumerate() {
            let f = Frame {
                axes: [a, b, 0, 0, 15000, 0],
                pads: [None, Some((0.5 + 0.05 * i as f32, 0.5))],
                ..Default::default()
            };
            let r = mapper.update(&f, 0, i as u64 * 10);
            let [px, py, _, _, travel, _] = r.axes;
            assert!(
                (i32::from(px) - left_x).abs() <= 1 && (i32::from(py) - left_y).abs() <= 1,
                "{curve} {i} {px} {py}"
            );
            assert_eq!((i32::from(travel) * 255 + 16383) / 32767, trigger);
            assert_eq!(r.buttons & (1 << 15) != 0, i == 5);
        }
    }
}

#[test]
fn preserve_every_game_vibration_level_except_explicit_earlier_export() {
    let mut layout = Layout::default();
    for strength in 0..=100 {
        layout.set_reduction(100 - strength).unwrap();
        let earlier = layout.for_earlier_versions();
        let needs = !strength.is_multiple_of(25);
        assert_eq!(layout.needs_v2(), needs);
        assert_eq!(layout.earlier_changes().len(), usize::from(needs));
        assert_eq!(100 - earlier.reduction(), (strength + 12) / 25 * 25);
        assert!(!earlier.needs_v2());
        assert_eq!(
            crate::feedback::scale_game(1000, 2000, layout.reduction()),
            (u16::from(strength) * 10, u16::from(strength) * 20)
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("quiet.json");
    layout.set_reduction(23).unwrap();
    layout.save(&file).unwrap();
    let exact = Layout::load(&file).unwrap();
    assert_eq!(exact.reduction(), 23);
    assert!(exact.earlier_changes()[0].contains("77% to 75%"));
    let compatible = dir.path().join("legacy.json");
    exact.for_earlier_versions().save(&compatible).unwrap();
    assert_eq!(Layout::load(&compatible).unwrap().reduction(), 25);
    assert_eq!(exact.reduction(), 23);
    assert!(layout.set_reduction(101).is_err());
}

#[test]
fn imported_titles_suggest_a_safe_portable_name_without_rewriting_the_input() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).unwrap();
    let item = Proposal::copy("Trek", &Layout::default());
    assert_eq!(suggested_name("  Scenic ride… ", true), "Scenic ride… copy");
    assert_eq!(suggested_name("NUL", false), "Controller layout");
    assert_eq!(suggested_name("games", false), "Controller layout");
    assert_eq!(suggested_name("../\u{202e}foo:bar.", false), "foo bar");
    for original in [
        "con:flight?.",
        "Clock|work",
        "Save me",
        &"🎮".repeat(100),
        &"A".repeat(120),
    ] {
        let name = suggested_name(original, true);
        let path = save_copy(&store, &name, &item, false).unwrap();
        assert_eq!(path.file_stem().unwrap().to_str(), Some(name.as_str()));
        assert_eq!(path.parent().unwrap(), store.directory().join("layouts"));
    }
}

#[test]
fn earlier_linux_feedback_follows_the_game_and_set_only() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("padrelay");
    fs::create_dir_all(old.join("games")).unwrap();
    let conf = "[buttons]\na=x\n[set.Flight Mode]\ntrigger=l4\n[set.Aim]\ntrigger=r4\n";
    let default = old.join("profile.conf");
    fs::write(&default, conf).unwrap();
    for game in ["alpha", "beta"] {
        fs::write(old.join("games").join(format!("{game}.conf")), conf).unwrap();
    }
    let index = old.join("games.json");
    fs::write(
        &index,
        json!({"version":1,"games":{
            "alpha":{"name":"Alpha"},"beta":{"name":"Beta"}
        }})
        .to_string(),
    )
    .unwrap();
    let feedback = old.join("feedback.json");
    let data = json!({"version":1, "battery_alert":15, "profiles":{
        "":{"aim":{"notice":2,"on_sound":"chime"}},
        "alpha":{
            " Flight    MODE ":{"notice":4,"vibration":52,"pulse_ms":60,"off_sound":"chime"},
            "aim":{"vibration":99}
        },
        "retired":{"aim":{"vibration":3}}
    }})
    .to_string();
    fs::write(&feedback, &data).unwrap();

    let items = earlier_profiles(tmp.path()).unwrap();
    assert_eq!(items.len(), 3);
    let blank = &feedback::Cue::default();
    assert_eq!(items[0].layout.cue(1).unwrap(), blank);
    assert_eq!(items[0].layout.cue(2).unwrap().on_sound, "chime");
    assert!(items[0].warnings.iter().any(|w| w.contains("15%")));
    let first = items.iter().find(|x| x.title == "Alpha").unwrap();
    assert_eq!(
        first.layout.cue(1).unwrap(),
        &feedback::Cue {
            notice: 4,
            vibration: 52,
            pulse_ms: 60,
            off_sound: "chime".into(),
            ..Default::default()
        }
    );
    assert_eq!(first.layout.cue(2).unwrap(), blank);
    assert!(
        first
            .warnings
            .iter()
            .any(|w| w.contains("invalid") && w.contains("Aim"))
    );
    let other = items.iter().find(|x| x.title == "Beta").unwrap();
    assert!(other.layout.cues().iter().all(|cue| cue == blank));
    // Manual import of a file from an arbitrary folder never discovers private cues.
    for path in [&default, &index] {
        for entry in from_file(path).unwrap() {
            assert!(entry.layout.cues().iter().all(|cue| cue == blank));
        }
    }
    assert_eq!(fs::read_to_string(&feedback).unwrap(), data);
    fs::remove_file(index).unwrap();
    let single = earlier_profiles(tmp.path()).unwrap().remove(0);
    assert_eq!(single.layout.cue(2).unwrap().notice, 2);
    for malformed in ["{", r#"{"version":99,"profiles":{}}"#] {
        fs::write(&feedback, malformed).unwrap();
        let recovered = earlier_profiles(tmp.path()).unwrap().remove(0);
        assert!(
            recovered
                .warnings
                .iter()
                .any(|w| w.contains("could not be read"))
        );
        assert_eq!(recovered.layout.digital(0, 0).output, 3);
        assert_eq!(fs::read_to_string(&feedback).unwrap(), malformed);
    }
}

#[test]
fn old_sound_libraries_are_read_only_on_opt_in_and_never_export_private_paths() {
    for windows in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let src = root.join(if windows { "PadRelay/data" } else { "padrelay" });
        let bank = src.join("sounds");
        fs::create_dir_all(&bank).unwrap();
        let store = Store::open(&root.join("Next")).unwrap();
        let wav = feedback::write_pcm(16000, 1, &[45, -21, 57, 89, 25]);
        let id = feedback::sound_id(&wav);
        let original = bank.join(format!("{id}.wav"));
        let path = if windows {
            let path = src.join("standalone-profiles.json");
            fs::write(
                &path,
                json!({"default":{"sets":[{"name":"Aim","hold":"l4","onSound":id}]}}).to_string(),
            )
            .unwrap();
            path
        } else {
            let path = src.join("profile.conf");
            fs::write(&path, "[set.Aim]\ntrigger=l4\n").unwrap();
            fs::write(
                src.join("feedback.json"),
                json!({"version":1,"profiles":{"":{"aim":{"on_sound":id}}}}).to_string(),
            )
            .unwrap();
            path
        };
        let item = earlier_profiles(root).unwrap().remove(0);
        assert!(item.offers_sound_copy());
        assert_eq!(item.attachments(), 0);
        let alone = from_file(&path).unwrap().remove(0);
        assert!(!alone.offers_sound_copy());
        assert_eq!(
            item.install(&store, false)
                .unwrap()
                .cue(1)
                .unwrap()
                .on_sound,
            "chime"
        );
        assert!(!store.sounds_dir().exists());
        // The file may have changed after preview. A digest mismatch must
        // leave both stores untouched, even if its name is a valid id.
        fs::write(&original, feedback::write_pcm(8000, 1, &[2, 3])).unwrap();
        assert_eq!(
            item.install(&store, true).unwrap().cue(1).unwrap().on_sound,
            "chime"
        );
        assert!(!store.sounds_dir().exists());
        fs::write(&original, &wav).unwrap();
        fs::write(bank.join(format!("{id}.txt")), "private-audio.wav").unwrap();
        let export = root.join("Portable.json");
        item.export(&store, &export, true).unwrap();
        let text = fs::read_to_string(&export).unwrap();
        assert!(!text.contains("private-audio") && !text.contains("PadRelay/data"));
        assert_eq!(from_file(&export).unwrap()[0].attachments(), 1);
        assert!(!store.sounds_dir().exists());
        assert_eq!(
            item.install(&store, true).unwrap().cue(1).unwrap().on_sound,
            id
        );
        assert_eq!(
            feedback::read_stored_wav(&store.sounds_dir(), &id).unwrap(),
            wav
        );
        assert_eq!(fs::read(&original).unwrap(), wav);
        assert_eq!(fs::read_dir(store.sounds_dir()).unwrap().count(), 1);
    }
}

#[test]
fn game_collection_defers_sounds_and_never_copies_an_unselected_game() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let old = root.join("sounds");
    fs::create_dir(&old).unwrap();
    let store = Store::open(&root.join("Next")).unwrap();
    let mut current = Library::default();
    current.add("Keep", root.join("one.exe"), None).unwrap();
    let mut items = Vec::new();
    for (name, sample) in [("one", 1), ("two", 2), ("three", 2)] {
        let path = root.join(format!("{name}.exe"));
        fs::write(&path, []).unwrap();
        let wave = feedback::write_pcm(16000, 1, &[sample, -1, 1]);
        let id = feedback::sound_id(&wave);
        fs::write(old.join(format!("{id}.wav")), &wave).unwrap();
        let mut layout = Layout::default();
        let n = layout.add_layer("Aim", 5, false, 0).unwrap();
        layout
            .set_cue(
                n,
                feedback::Cue {
                    on_sound: id,
                    vibration: 2,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut p = Proposal::copy(name, &layout);
        p.executables.push(path);
        p.earlier_sounds = Some(old.clone());
        items.push(p);
    }
    let mut skip = plan_games(&current, &items, &store).unwrap();
    assert_eq!(skip.added, 2);
    assert!(skip.offers_sound_copy());
    skip.choose_sounds(&store, false).unwrap();
    let mut take = plan_games(&current, &items, &store).unwrap();
    assert!(!store.sounds_dir().exists());
    take.choose_sounds(&store, true).unwrap();
    for game in [2, 3] {
        let silent = skip.draft.profile(game).unwrap().layout.cue(1).unwrap();
        assert_eq!(silent.on_sound, "chime");
        assert_eq!(silent.vibration, 2);
        assert_eq!(
            take.draft.profile(game).unwrap().layout,
            items[game - 1].layout
        );
    }
    assert_eq!(take.draft.games[0], current.games[0]);
    assert_eq!(fs::read_dir(store.sounds_dir()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(old).unwrap().count(), 2);
    assert_eq!(current.games.len(), 1);
}

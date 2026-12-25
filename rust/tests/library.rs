use padrelay::{
    actions::{self, EDITOR, IDS, Outputs},
    engine::{Binding, Mode},
    input::Frame,
    layout::{Layout, Shortcut},
    profiles::{Library, Store},
    runtime::Mapper,
};
use std::fs;

fn button(output: u8) -> Binding {
    Binding {
        output,
        ..Binding::default()
    }
}

#[test]
fn only_portable_outputs_survive_share_and_gameplay() {
    let dir = tempfile::tempdir().unwrap();
    for n in 1..IDS.len() {
        let mut layout = Layout::default();
        let action = button(n as u8);
        layout.set_binding(0, 15, action);
        let path = dir.path().join(format!("Test-{n}.json"));
        layout.save(&path).unwrap();
        let imported = Layout::load(&path).unwrap();
        let private = n == actions::OPEN_APP as usize;
        assert_eq!(
            imported.binding(0, 15),
            if private { Binding::default() } else { action }
        );
        assert_eq!(imported.uses_desktop(), actions::is_desktop(n as u8));
        let mut mapper = Mapper::new(&imported, Default::default());
        let s = mapper.update(&Frame::default(), 1 << 15, 1);
        if private {
            assert!(s.actions.is_empty());
            assert_eq!(s.app_presses, 0);
        } else {
            assert!(s.actions.contains(n as u8));
        }
        if n >= 18 {
            assert_eq!(s.buttons, 0);
            assert_eq!(s.axes, [0; 6]);
        }
        assert!(mapper.update(&Frame::default(), 0, 2).actions.is_empty());
        assert!(layout.save(&path).is_err());
    }
}

#[test]
fn delayed_editor_tap_and_paired_set_are_independent() {
    let mut l = Layout::default();
    l.set_binding(0, 10, button(EDITOR));
    let quick = l.add_layer("Quick", 10, false, 250).unwrap();
    let pair = Shortcut {
        source: 10,
        second: Some(8),
        ..Default::default()
    };
    let alt = l.configure_set(None, "Alternate", pair).unwrap();
    assert!(
        l.configure_set(
            None,
            "Reverse",
            Shortcut {
                source: 8,
                second: Some(10),
                ..pair
            }
        )
        .is_err()
    );
    assert!(
        l.configure_set(
            Some(alt),
            "Reverse",
            Shortcut {
                source: 8,
                second: Some(8),
                ..pair
            }
        )
        .is_err()
    );
    assert_eq!(l.switch(alt), Some(pair));
    let key = actions::index("key-222").unwrap();
    let mouse = actions::index("mouse-back").unwrap();
    l.set_binding(
        alt,
        0,
        Binding {
            mode: Mode::Rapid,
            rate: 1,
            output: key,
            also: mouse,
            delay_ms: 0,
        },
    );
    l.configure_set(Some(alt), "New name", pair).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("pair.json");
    l.save(&path).unwrap();
    let loaded = Layout::load(&path).unwrap();
    assert_eq!(loaded, l);
    let mut e = loaded.engine();
    let steam = 1 << 10;
    e.update(steam, 0);
    assert!(!e.outputs().contains(EDITOR));
    e.update(0, 120);
    assert!(e.outputs().contains(EDITOR));
    e.update(0, 170);
    assert!(e.outputs().is_empty());
    e.update(steam, 200);
    e.update(steam, 450);
    assert_eq!(e.active_layer(), quick);
    e.update(0, 470);
    assert!(e.outputs().is_empty());
    let combo = steam | (1 << 8) | 1;
    e.update(combo, 500);
    assert_eq!(e.active_layer(), alt);
    assert_eq!(e.outputs(), Outputs::pair(key, mouse));
    e.update(combo, 1050);
    assert!(e.outputs().is_empty());
    assert_eq!(e.rates(), 2);
    assert_eq!(e.repeating(), Outputs::pair(key, mouse));
    e.update(0, 1200);
    assert!(e.outputs().is_empty());
    assert!(e.repeating().is_empty());
    assert_eq!(e.active_layer(), 0);
}

#[test]
fn game_alias_copy_and_dated_copies() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let mut lib = store.load().unwrap();
    lib.default.layout.set_binding(0, 0, button(2));
    let original = dir.path().join("Title.exe");
    let game = lib.add("Alpha", original.clone(), None).unwrap();
    assert_eq!(lib.profile(game).unwrap().layout.binding(0, 0).output, 1);
    let beta = lib
        .add("Beta", dir.path().join("Beta.exe"), Some(0))
        .unwrap();
    assert_eq!(lib.profile(beta).unwrap().layout.binding(0, 0).output, 2);
    let alias = dir.path().join("Alt.exe");
    lib.link(game, alias.clone()).unwrap();
    assert_eq!(lib.find(&alias), Some(game));
    assert!(lib.link(beta, original.clone()).is_err());
    assert_eq!(lib.add("Avoid replacement", alias, Some(0)).unwrap(), game);
    assert_eq!(lib.match_list().1, vec![1, 1, 2]);
    for n in 4..=8 {
        lib.profile_mut(game).unwrap().tuning.deadzone = n;
        assert_eq!(store.save(&lib).unwrap(), None);
        assert_eq!(store.load().unwrap(), lib);
        // Saving alone leaves no dated copy. An unchanged library adds none.
        assert_eq!(store.list().len(), n as usize - 4);
        store.keep(&lib).unwrap();
        store.keep(&lib).unwrap();
    }
    let list = store.list();
    assert_eq!(list.len(), 5);
    let prior = store.restore(&list[2]).unwrap();
    assert_eq!(prior.profile(game).unwrap().tuning.deadzone, 6);
    let (date, earlier) = store.earlier(&lib, game).unwrap();
    assert_eq!((date, earlier.tuning.deadzone), (list[1].date, 7));
    assert!(store.earlier(&lib, beta).is_none());
    for n in 0..40 {
        lib.profile_mut(beta).unwrap().tuning.deadzone = n;
        store.keep(&lib).unwrap();
    }
    assert_eq!(store.list().len(), 30);
    assert!(store.save(&lib).unwrap().is_none());
    assert_eq!(store.load().unwrap(), lib);
    assert_eq!(prior.games[0].executables[0], original);
    let export = dir.path().join("share.json");
    lib.profile(game).unwrap().layout.save(&export).unwrap();
    let portable = fs::read_to_string(export).unwrap();
    assert!(!portable.contains("Title.exe"));
    assert!(!portable.contains("Alpha"));
    assert!(!portable.contains("executables"));
}

#[test]
fn migration_corrupt_recovery_and_external_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    let mut old = Layout::default();
    old.set_binding(0, 0, button(3));
    old.add_layer("Alternate", 0, false, 0).unwrap();
    old.save_preferences(&Default::default(), &path).unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let mut lib = store.load().unwrap();
    assert_eq!(lib.default.layout, old);
    lib.default.layout.remove_layer(1);
    assert_eq!(lib.default.layout.binding(0, 0), button(3));
    assert!(store.save(&lib).unwrap().is_none());
    fs::write(&path, b"broken settings").unwrap();
    assert!(store.save(&Library::default()).is_err());
    let mut damaged = Store::open(dir.path()).unwrap();
    assert!(damaged.load().is_err());
    let recover = damaged.newest().unwrap();
    assert_eq!(recover, lib);
    assert_eq!(fs::read(&path).unwrap(), b"broken settings");
    assert!(damaged.save(&recover).unwrap().is_none());
    assert_eq!(damaged.load().unwrap(), lib);
    assert!(
        fs::read_dir(dir.path().join("backups"))
            .unwrap()
            .flatten()
            .any(|f| fs::read(f.path()).unwrap() == b"broken settings")
    );
}

#[test]
fn two_copies_saving_at_once_never_overwrite_each_other() {
    let dir = tempfile::tempdir().unwrap();
    for round in 0..40u8 {
        let start = std::sync::Barrier::new(2);
        let saved = std::thread::scope(|s| {
            let copies = [0, 1].map(|who| {
                let (start, path) = (&start, dir.path());
                s.spawn(move || {
                    let mut store = Store::open(path).unwrap();
                    let mut lib = Library::default();
                    // Never the same controls as in the round before.
                    let output = 1 + (round * 2 + who) % 12;
                    lib.default.layout.set_binding(0, 0, button(output));
                    start.wait();
                    store.save(&lib).is_ok().then_some(lib)
                })
            });
            copies.map(|copy| copy.join().unwrap())
        });
        let winner = match saved {
            [Some(lib), None] | [None, Some(lib)] => lib,
            other => panic!("{} copies saved", other.iter().flatten().count()),
        };
        assert_eq!(Store::open(dir.path()).unwrap().load().unwrap(), winner);
    }
}

#[test]
fn calibration_and_battery_settings_stay_in_private_storage() {
    use padrelay::{
        calibration::TriggerRange,
        profiles::{Library, Store},
    };
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(tmp.path()).unwrap();
    let mut lib = Library::default();
    lib.calibration[1].triggers[0] = TriggerRange { min: 3, max: 87 };
    lib.battery_alert = 25;
    store.save(&lib).unwrap();
    assert_eq!(store.load().unwrap(), lib);
    let path = tmp.path().join("Exchange.json");
    lib.default.layout.save(&path).unwrap();
    let data = std::fs::read_to_string(path).unwrap().to_lowercase();
    assert!(!data.contains("calibration") && !data.contains("battery"));
    lib.battery_alert = 24;
    assert!(store.save(&lib).is_err());
    lib.battery_alert = 25;
    lib.calibration[1].triggers[0].max = 1;
    assert!(store.save(&lib).is_err());
    assert_eq!(store.load().unwrap().battery_alert, 25);
}

#[test]
fn stored_wav_is_content_addressed_and_played_without_exporting_the_label() {
    use padrelay::feedback::{self, Cue, Player};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let wav = feedback::write_pcm(16000, 1, &[100, 200, -300, 400]);
    let id = feedback::sound_id(&wav);
    let sounds = store.sounds_dir();
    assert!(store.install_sound("../outside", &wav, None).is_err());
    assert!(store.install_sound(&"0".repeat(64), &wav, None).is_err());
    store
        .install_sound(&id, &wav, Some("../personal.wav"))
        .unwrap();
    assert!(feedback::read_sound_label(&sounds, &id).is_none());
    store.install_sound(&id, &wav, Some("Reel.wav")).unwrap();
    assert_eq!(
        feedback::read_sound_label(&sounds, &id).as_deref(),
        Some("Reel.wav")
    );
    let on = feedback::switch_cue(
        &[Cue {
            on_sound: id.clone(),
            ..Cue::default()
        }],
        &["Fishing"],
        0,
        1,
    )
    .unwrap();
    let play = || {
        let (tx, rx) = std::sync::mpsc::channel();
        let speaker = Player::new(move |pcm| {
            tx.send(pcm.to_vec()).unwrap();
        });
        speaker.play_cue(sounds.clone(), &on);
        speaker.close();
        rx.try_recv().unwrap()
    };
    assert_eq!(play(), feedback::playback_wav(&wav));
    let path = sounds.join(feedback::sound_wav_name(&id).unwrap());
    fs::write(&path, b"unexpected data").unwrap();
    assert_eq!(play(), feedback::chime(true));
    assert!(store.install_sound(&id, &wav, None).is_err());
    assert_eq!(fs::read(path).unwrap(), b"unexpected data");
}

#[cfg(unix)]
#[test]
fn never_open_a_wav_fifo_or_write_into_a_linked_sound_directory() {
    use padrelay::feedback;
    use std::{
        ffi::CString,
        os::unix::{ffi::OsStrExt, fs::symlink},
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let other = tempfile::tempdir().unwrap();
    symlink(other.path(), store.sounds_dir()).unwrap();
    let wav = feedback::write_pcm(16000, 1, &[1, -1, 1, -1]);
    assert!(
        store
            .install_sound(&feedback::sound_id(&wav), &wav, None)
            .is_err()
    );
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    let pipe = dir.path().join("pipe.wav");
    let name = CString::new(pipe.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert!(feedback::import_wav(&pipe).is_err());
}

#[test]
fn a_different_saved_library_never_goes_live_without_review() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Store::open(dir.path()).unwrap();
    let mut store = open();
    let absent = store.revision();
    let mut library = Library::default();
    assert_eq!(open().load_reviewed(absent).unwrap(), library);
    store.save(&library).unwrap();
    let initial = store.revision();
    assert_ne!(initial, absent);
    assert!(open().load_reviewed(absent).is_err());
    library
        .default
        .layout
        .set_binding(0, 0, button(actions::KEYBOARD));
    let mut external = open();
    external.save(&library).unwrap();
    assert!(open().load_reviewed(initial).is_err());
    assert_eq!(open().load_reviewed(external.revision()).unwrap(), library);
    fs::remove_file(dir.path().join("preferences.json")).unwrap();
    assert!(open().load_reviewed(initial).is_err());
}

#[test]
fn display_preferences_are_local_and_leave_the_gameplay_revision_untouched() {
    use padrelay::profiles::DisplayOptions;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("new");
    let mut store = Store::open(&dir).unwrap();
    assert_eq!(store.display_options().unwrap(), DisplayOptions::default());
    assert!(!dir.exists());
    let next = DisplayOptions {
        oled: Some(true),
        open_maximized: true,
        reduce_motion: true,
        play_on_switch: false,
        protect_input: false,
        pad_pointer: !cfg!(windows),
    };
    store.save_display_options(&next).unwrap();
    let settings = dir.join("padrelay-next-display.json");
    assert!(settings.is_file());
    assert!(!dir.join("preferences.json").exists());
    assert!(store.list().is_empty());
    let library = Library::default();
    store.save(&library).unwrap();
    store.keep(&library).unwrap();
    let count = store.list().len();
    let revision = store.revision();
    let restored = Store::open(&dir).unwrap();
    assert_eq!(restored.display_options().unwrap(), next);
    // Files from the first preview predate the app-switching toggle.
    fs::write(&settings, br#"{"open_maximized":true}"#).unwrap();
    let old = restored.display_options().unwrap();
    assert!(old.open_maximized && old.play_on_switch && old.protect_input);
    assert_eq!(old.pad_pointer, cfg!(windows));
    restored
        .save_display_options(&DisplayOptions::default())
        .unwrap();
    let saved = fs::read_to_string(&settings).unwrap();
    assert!(!saved.contains("protect_input") && !saved.contains("pad_pointer"));
    assert_eq!(restored.load_reviewed(revision).unwrap(), library);
    assert_eq!(restored.list().len(), count);
    assert!(Layout::default().save(&settings).is_err());
    assert!(Layout::load(&settings).is_err());
    fs::write(&settings, br#"{"contrast":true,"open_maximized":true}"#).unwrap();
    let old = store.display_options().unwrap();
    assert!(!old.reduce_motion && old.open_maximized && old.oled == Some(true));
    let future = br#"{"contrast":true,"custom":7}"#;
    fs::write(&settings, future).unwrap();
    assert!(store.save_display_options(&next).is_err());
    assert_eq!(fs::read(settings).unwrap(), future);
}

#[test]
fn a_moved_game_keeps_its_layout_and_only_changes_the_selected_link() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name| dir.path().join(name);
    let mut library = Library::default();
    let drift = library.add("Drift", file("one.exe"), None).unwrap();
    let other = library.add("Drift", file("two.exe"), None).unwrap();
    library.link(drift, file("store-copy.exe")).unwrap();
    library
        .profile_mut(drift)
        .unwrap()
        .layout
        .set_binding(0, 15, button(3));
    let before = library.clone();
    for invalid in [
        "",
        "    ",
        "Bad\nname",
        "Spoof\u{202e}exe",
        &"X".repeat(129),
    ] {
        assert!(library.rename(drift, invalid).is_err());
    }
    for index in [0, 3, usize::MAX] {
        assert!(library.rename(index, "Name").is_err());
        assert!(library.relink(index, 0, file("test.exe")).is_err());
        assert!(library.unlink(index, 0).is_err());
    }
    assert!(library.relink(drift, 0, file("two.exe")).is_err());
    assert!(library.relink(drift, 0, file("store-copy.exe")).is_err());
    assert!(library.relink(drift, 2, file("new.exe")).is_err());
    assert!(library.relink(drift, 0, "relative.exe".into()).is_err());
    assert!(library.unlink(drift, usize::MAX).is_err());
    assert!(library.unlink(other, 0).is_err());
    library.relink(drift, 0, file("one.exe")).unwrap();
    assert_eq!(library, before);

    library.rename(drift, "  Drift Rally  ").unwrap();
    library.relink(drift, 0, file("moved.exe")).unwrap();
    library.unlink(drift, 1).unwrap();
    assert_eq!(library.title(drift), "Drift Rally");
    for title in ["dRIft", "All games", "Default profile", "Automatic"] {
        assert!(library.rename(drift, title).is_err());
    }
    assert_eq!(library.find(&file("moved.exe")), Some(drift));
    assert_eq!(library.find(&file("one.exe")), None);
    assert_eq!(library.find(&file("store-copy.exe")), None);
    assert_eq!(library.profile(drift), before.profile(drift));
    assert_eq!(library.games[1], before.games[1]);
    let mut store = Store::open(dir.path()).unwrap();
    store.save(&library).unwrap();
    let loaded = store.load().unwrap();
    assert_eq!(loaded, library);
    assert_eq!(loaded.corresponding(&library, drift), Some(drift));
    assert_eq!(loaded.corresponding(&before, drift), None);
    let data = serde_json::to_value(&loaded).unwrap();
    assert_eq!(data["games"][0].as_object().unwrap().len(), 3);
}

use super::*;

#[test]
fn defaults_are_silent_and_all_pairs_are_valid() {
    let settings = Settings::default();
    assert!(!settings.any_enabled());
    assert!(settings.valid());
    for item in BUILTINS {
        assert!(duration_ms(item.wav).unwrap() < GOODBYE_MS);
        assert_eq!(feedback::clean_wav(item.wav).unwrap(), item.wav);
    }
}

#[cfg(feature = "editor")]
#[test]
fn check_local_audio_fixture() {
    // Optional QA fixture. Never copy an original recording or print its
    // path, name, tags or contents. Exercise the actual importer and codecs.
    let Some(file) = std::env::var_os("PADRELAY_CHECK_AUDIO_FILE") else {
        return;
    };
    let src = import::Track::open(Path::new(&file), &Default::default()).unwrap();
    let wav = src.clip(0, src.duration_ms().min(MAX_MS)).unwrap();
    println!(
        "{} Hz, {} channels, {} ms",
        src.rate,
        src.channels,
        src.duration_ms()
    );
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    let s = store
        .add_clip(&Settings::default(), "My sound", &wav, Some(Event::Connect))
        .unwrap();
    let copy = load(temp.path(), &s.cue(Event::Connect).sound).unwrap();
    assert_eq!(wav, copy);
    for product in 0x1302..=0x1305 {
        let clip = crate::locator::audio::Clip::encode(&copy, product, Level::Normal).unwrap();
        println!(
            "{product:#06x}  {} samples  {} µs",
            clip.len(),
            clip.elapsed_us(clip.len())
        );
    }
}

fn wave(ms: u32) -> Vec<u8> {
    let samples: Vec<i16> = (0..ms * 8)
        .map(|i| (((i as f64) * std::f64::consts::TAU * 280.0 / 8000.0).sin() * 15000.0) as i16)
        .collect();
    feedback::write_pcm(8000, 1, &samples)
}

#[test]
fn importing_for_find_does_not_change_an_enabled_event() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let mut s = Settings::default();
    s.events[0].enabled = true;
    s.events[0].level = Level::Quiet;
    store.save_sounds(&Settings::default(), &s).unwrap();
    let clip = wave(30_000);
    let next = store.add_clip(&s, "My whistle", &clip, None).unwrap();
    assert_eq!(next.events, s.events);
    assert_eq!(settings(tmp.path()).unwrap(), next);
    let finder = crate::locator::Settings {
        tone: crate::locator::Tone::Custom,
        level: Level::Normal,
        custom: next.library[0].id.clone(),
    };
    store.save_finder_settings(&finder).unwrap();
    assert_eq!(
        store
            .finder_settings()
            .unwrap()
            .wav(&store.sounds_dir())
            .unwrap(),
        clip
    );
    assert_eq!(next.library[0].duration_ms, 30_000);
    let custom = store
        .add_clip(&next, "My whistle", &clip, Some(Event::Disconnect))
        .unwrap();
    assert_eq!(custom.library, next.library);
    assert_eq!(custom.cue(Event::Disconnect).sound, finder.custom);
    assert_eq!(custom.cue(Event::Connect), s.cue(Event::Connect));
}

#[test]
fn settings_are_private_validated_opt_in_and_non_destructive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let store = Store::open(root).unwrap();
    let initial = settings(root).unwrap();
    assert_eq!(initial, Settings::default());
    store.save_sounds(&initial, &initial).unwrap();
    assert!(root.read_dir().unwrap().next().is_none());
    let mut changed = initial.clone();
    changed.events[0].enabled = true;
    changed.events[1].level = Level::Quiet;
    changed.events[2].sound = "orbit-off".into();
    store.save_sounds(&initial, &changed).unwrap();
    assert_eq!(settings(root).unwrap(), changed);
    assert!(!root.join("preferences.json").exists());
    assert!(!store.sounds_dir().exists());
    assert!(store.save_sounds(&initial, &initial).is_err());
    let path = root.join(SETTINGS_FILE);
    assert!(crate::layout::Layout::default().save(&path).is_err());
    assert!(feedback::check_export_destination(&path, root).is_err());
    for bad in ["../nowhere", "c:/private.wav", "", &"x".repeat(64)] {
        let mut edited = changed.clone();
        edited.events[0].sound = bad.to_owned();
        assert!(store.save_sounds(&changed, &edited).is_err());
    }
    std::fs::write(&path, br#"{"version":423}"#).unwrap();
    assert!(store.save_sounds(&changed, &initial).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), br#"{"version":423}"#);
}

#[test]
fn hash_only_library_and_scoped_pending_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let wav = wave(4478);
    let (hash, file) = store.stage_sound(&wav).unwrap();
    let source = Selection {
        sound: hash.clone(),
        level: Level::Normal,
        goodbye: false,
        draft: true,
    };
    assert_eq!(source.audio(tmp.path()).unwrap(), wav);
    assert!(load(tmp.path(), &hash).is_err());
    drop(file);
    assert!(source.audio(tmp.path()).is_err());
    assert!(feedback::clean_wav(&wav).is_err());
    let mut s = store
        .add_clip(&Settings::default(), "Bell", &wav, Some(Event::Connect))
        .unwrap();
    let id = s.cue(Event::Connect).sound.clone();
    assert!(!s.any_enabled());
    assert_eq!(hash, id);
    assert_eq!(load(tmp.path(), &id).unwrap(), wav);
    assert!(!store.sounds_dir().exists());
    let other = store
        .add_clip(&s, "My other bell", &wav, Some(Event::Connect))
        .unwrap();
    assert_eq!(other, s);
    let prev = s.clone();
    s.events[1].enabled = true;
    s.events[1].sound = id.clone();
    store.save_sounds(&prev, &s).unwrap();
    let farewell = Selection::from_cue(s.cue(Event::SteamHold), Event::SteamHold)
        .audio(tmp.path())
        .unwrap();
    assert_eq!(duration_ms(&farewell), Some(GOODBYE_MS));
    assert_eq!(&farewell[farewell.len() - 2..], &[0, 0]);
    assert_eq!(load(tmp.path(), &id).unwrap(), wav);
    let s = store.remove_clip(&s, &id).unwrap();
    assert_eq!(s, Settings::default());
    assert!(load(tmp.path(), &id).is_err());
}

#[test]
fn reuse_only_verified_previews_and_disambiguate_clip_names() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let wav = wave(201);
    let (id, preview) = store.stage_sound(&wav).unwrap();
    let file = preview.keep().unwrap();
    let (_, recovered) = store.stage_sound(&wav).unwrap();
    drop(recovered);
    assert!(!file.exists());
    std::fs::write(&file, b"unrelated file").unwrap();
    assert!(store.stage_sound(&wav).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"unrelated file");
    let name = "音".repeat(48);
    let first = store
        .add_clip(&Settings::default(), &name, &wav, Some(Event::SteamHold))
        .unwrap();
    assert_eq!(first.cue(Event::SteamHold).sound, id);
    let second = store
        .add_clip(&first, &name, &wave(202), Some(Event::Connect))
        .unwrap();
    assert_eq!(second.library[1].name, format!("{} (2)", "音".repeat(44)));
    assert!(!second.any_enabled());
    assert_eq!(settings(tmp.path()).unwrap(), second);
    assert!(
        store
            .add_clip(&first, "stale", &wave(300), Some(Event::Disconnect))
            .is_err()
    );
    assert!(load(tmp.path(), &feedback::sound_id(&wave(300))).is_err());
}

#[test]
fn reject_bad_headers_paths_and_mutated_content() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let wav = wave(200);
    for idx in [0, 4, 8, 12, 16, 20, 22, 24, 28, 32, 34, 36, 40] {
        let mut damaged = wav.clone();
        damaged[idx] ^= 0xff;
        assert!(duration_ms(&damaged).is_none(), "offset {idx}");
        assert!(speaker_wav(damaged, Level::Normal).is_err());
    }
    for name in ["a/b", "..\\bad", "C:drive", "\u{202e}abc", "  ", "tone\n"] {
        assert!(!valid_name(name));
    }
    let s = store
        .add_clip(&Settings::default(), "My bell", &wav, Some(Event::Connect))
        .unwrap();
    let id = s.cue(Event::Connect).sound.clone();
    let file = tmp.path().join(CLIPS).join(format!("{id}.wav"));
    std::fs::write(&file, wave(99)).unwrap();
    assert!(load(tmp.path(), &id).is_err());
    store.remove_clip(&s, &id).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), wave(99));
    assert!(
        !Selection {
            sound: "../other".into(),
            level: Level::Normal,
            goodbye: false,
            draft: false
        }
        .valid()
    );
}

#[cfg(feature = "editor")]
#[test]
fn long_source_trim_is_local_precise_and_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("Clip.WAV");
    let input = wave(41_337);
    std::fs::write(&file, &input).unwrap();
    let audio = import::Track::open(&file, &Default::default()).unwrap();
    assert_eq!(audio.name, "Clip");
    assert_eq!(audio.duration_ms(), 41_337);
    let bars = audio.waveform(144);
    assert_eq!(bars.len(), 144);
    assert!(bars.iter().all(|&height| height > 0.5 && height < 1.0));
    assert!(audio.clip(0, 30001).is_err());
    assert!(audio.clip(u32::MAX - 1, 50).is_err());
    assert!(audio.clip(40000, 1400).is_err());
    let saved = audio.clip(11_337, 30_000).unwrap();
    assert_eq!(duration_ms(&saved), Some(MAX_MS));
    assert_eq!(&saved[44..46], &[0, 0]);
    for (product, samples) in [
        (0x1302, 240_000),
        (0x1304, 120_000),
        (0x1303, if cfg!(windows) { 120_000 } else { 30_000 }),
    ] {
        let clip = crate::locator::audio::Clip::encode(&saved, product, Level::Normal).unwrap();
        assert_eq!(clip.len(), samples);
        assert_eq!(clip.elapsed_us(samples), 30_000_000);
        let sent: usize = (0..samples)
            .step_by(31)
            .map(|i| {
                let packet = clip.packet(i);
                assert_eq!(packet[0], 0x88);
                assert!((1..=31).contains(&packet[1]));
                packet[1] as usize
            })
            .sum();
        assert_eq!(sent, samples);
    }
    assert_eq!(std::fs::read(file).unwrap(), input);
}

#[cfg(feature = "editor")]
#[test]
fn reject_links_bad_audio_oversize_silence_and_cancel() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("demo.mp3");
    std::fs::write(&path, b"not audio").unwrap();
    assert!(import::Track::open(&path, &Default::default()).is_err());
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(import::MAX_SOURCE + 1).unwrap();
    drop(file);
    assert!(import::Track::open(&path, &Default::default()).is_err());
    let path = tmp.path().join("calm.wav");
    std::fs::write(&path, feedback::write_pcm(8000, 1, &[0; 800])).unwrap();
    assert!(
        import::Track::open(&path, &Default::default())
            .unwrap()
            .clip(0, 100)
            .is_err()
    );
    std::fs::write(&path, wave(333)).unwrap();
    assert!(import::Track::open(&path, &true.into()).is_err());
    let alias = tmp.path().join("alias.wav");
    std::fs::hard_link(&path, &alias).unwrap();
    assert!(import::Track::open(&alias, &Default::default()).is_err());
}

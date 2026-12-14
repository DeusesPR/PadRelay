use super::*;
use padrelay::{
    feedback,
    locator::{Level, Settings, Tone},
    profiles::Store,
    relay::{Find, FindStatus, Notice, Request},
};

fn begin(
    relay: &mut Relay,
    ticket: u32,
    slot: usize,
    tone: Tone,
    custom: &str,
    preview: bool,
) -> Result<(), String> {
    let request = Request::Locate(Find {
        ticket,
        slot,
        id: 11 + slot as u32,
        product: 0x1302,
        preview,
        sound: Settings {
            tone,
            level: Level::Normal,
            custom: custom.into(),
        },
    });
    relay.send(&serde_json::to_string(&request).unwrap())
}

fn expect(relay: &mut Relay, ticket: u32, status: FindStatus) -> Result<(), String> {
    let label = serde_json::to_string(&Notice::Finder(ticket, status)).unwrap();
    wait_line(relay, &label, |line| line == label)?;
    Ok(())
}

pub(super) fn steam_input(relay: &mut Relay, dir: &Path) -> Result<(), String> {
    // Translated pads can rumble but are never treated as physical HID
    // devices, even if a direct reader previously used the same slot.
    for (ticket, tone, preview) in [
        (40, Tone::Ring, true),
        (41, Tone::Beacon, false),
        (42, Tone::Custom, false),
        (43, Tone::Buzz, true),
    ] {
        let mut sound = Settings {
            tone,
            ..Default::default()
        };
        if tone == Tone::Custom {
            sound.custom = "d".repeat(64);
        }
        let q = Request::Locate(Find {
            ticket,
            slot: 0,
            id: 77,
            product: 0x11ff,
            sound,
            preview,
        });
        relay.send(&serde_json::to_string(&q).unwrap())?;
        if preview && tone != Tone::Buzz {
            expect(relay, ticket, FindStatus::NoAudio)?;
            continue;
        }
        expect(relay, ticket, FindStatus::Vibrating)?;
        relay.send("\"StopLocator\"")?;
        expect(relay, ticket, FindStatus::Stopped)?;
    }
    let buzz = fs::read_to_string(dir.join("session.rumble")).unwrap();
    assert_eq!(buzz.matches("77 34000 34000 210").count(), 3);
    assert_eq!(buzz.matches("77 0 0 0").count(), 3);
    assert!(!dir.join("session.hid").exists());
    Ok(())
}

#[test]
fn finder_uses_one_pad_swallows_found_press_and_stops_on_exit() -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    compile_fixture(dir)?;
    let cursor = dir.join("session.cursor");
    let hid = || fs::read_to_string(dir.join("session.hid")).unwrap_or_default();
    let script = "\
poll 1000000000
add 11 0x28de 0x1302
state 11 path first
add 12 0x28de 0x1302
state 12 path second
add 13 0x28de 0x1302
state 13 path third-mismatch
add 14 0x28de 0x1302
state 14 path fourth-busy
end
poll 1100000000
button 11 5 1 1060000000
button 11 5 0 1070000000
end
poll 1200000000
button 12 5 1 1170000000
button 12 0 1 1180000000
end
poll 1300000000
button 12 0 0 1290000000
end
poll 1400000000
button 12 5 0 1370000000
button 12 5 1 1390000000
end
poll 1500000000
button 12 5 0 1480000000
end
poll 2500000000
end
poll 33000000000
end
poll 33020000000
end
poll 33040000000
end
poll 33120000000
end
poll 33200000000
button 11 5 1 33180000000
button 11 5 0 33190000000
end
poll 33400000000
remove 12
add 21 0x28de 0x1302
state 21 path replacement
end
";
    let mut relay = spawn_script(dir, &[], script)?;
    wait_line(&mut relay, "four pads", |s| has_ids(s, "11,12,13,14"))?;
    begin(&mut relay, 1, 1, Tone::Ring, "", false)?;
    expect(&mut relay, 1, FindStatus::Ringing)?;
    assert_eq!(hid().lines().collect::<Vec<_>>(), ["12 85020cfa"]);
    for (step, stamp) in [(1, 1100), (2, 1200), (3, 1300), (4, 1400), (5, 1500)] {
        set_cursor(&cursor, step)?;
        let line = wait_line(&mut relay, "button state", |s| {
            s.contains(&format!("\"time_ms\":{stamp}"))
        })?;
        let Notice::Input(s, edges) = serde_json::from_str(&line).unwrap() else {
            panic!()
        };
        let steam = 1 << 10;
        if step == 1 {
            assert!(
                edges
                    .iter()
                    .any(|e| e.slot == 0 && e.frame.buttons & steam != 0)
            );
            assert_eq!(hid().lines().count(), 1);
        }
        if step == 2 {
            expect(&mut relay, 1, FindStatus::Found)?;
            assert_eq!(s.frames[1].unwrap().buttons, 1);
            assert!(hid().lines().last() == Some("12 82020000"));
        }
        if step == 2 || step == 3 {
            assert!(edges.iter().all(|e| e.frame.buttons & steam == 0));
            assert_eq!(s.frames[1].unwrap().buttons & steam, 0);
        }
        if step == 4 {
            assert_ne!(s.frames[1].unwrap().buttons & steam, 0);
        }
    }
    begin(&mut relay, 2, 0, Tone::Trill, "", true)?;
    expect(&mut relay, 2, FindStatus::Ringing)?;
    set_cursor(&cursor, 6)?;
    expect(&mut relay, 2, FindStatus::Finished)?;
    assert!(hid().contains("11 850203fa"));
    begin(&mut relay, 3, 0, Tone::Ring, "", false)?;
    expect(&mut relay, 3, FindStatus::Ringing)?;
    set_cursor(&cursor, 7)?;
    expect(&mut relay, 3, FindStatus::TimedOut)?;
    let before = hid();
    begin(&mut relay, 4, 2, Tone::Ring, "", true)?;
    expect(&mut relay, 4, FindStatus::NoAudio)?;
    begin(&mut relay, 5, 2, Tone::Ring, "", false)?;
    expect(&mut relay, 5, FindStatus::Vibrating)?;
    relay.send("\"StopLocator\"")?;
    expect(&mut relay, 5, FindStatus::Stopped)?;
    assert_eq!(hid(), before);
    let log = fs::read_to_string(dir.join("session.rumble")).unwrap();
    assert!(log.contains("13 34000 34000 210") && log.contains("13 0 0 0"));

    let store = Store::open(&dir.join("PadRelay-Next")).unwrap();
    let samples = (0..160)
        .map(|i| if i % 24 < 12 { 10000 } else { -10000 })
        .collect::<Vec<i16>>();
    let wav = feedback::write_pcm(8000, 1, &samples);
    let id = feedback::sound_id(&wav);
    store.install_sound(&id, &wav, None)?;
    begin(&mut relay, 6, 3, Tone::Custom, &id, true)?;
    expect(&mut relay, 6, FindStatus::Ringing)?;
    set_cursor(&cursor, 8)?;
    expect(&mut relay, 6, FindStatus::NoAudio)?;
    assert!(hid().lines().last() == Some("14 86020208"));
    assert!(!hid().contains("14 86010200"));
    // Cancel while the rejection is queued but before the next packet.
    begin(&mut relay, 16, 3, Tone::Custom, &id, true)?;
    expect(&mut relay, 16, FindStatus::Ringing)?;
    relay.send("\"StopLocator\"")?;
    expect(&mut relay, 16, FindStatus::Stopped)?;
    assert!(!hid().contains("14 86010200"));
    begin(&mut relay, 7, 0, Tone::Custom, &id, true)?;
    expect(&mut relay, 7, FindStatus::Ringing)?;
    set_cursor(&cursor, 9)?;
    let deadline = Instant::now() + PHASE;
    while !hid().contains("11 881f") {
        if Instant::now() > deadline {
            return Err(format!("No audio packet\n{}", relay.dump()));
        }
        thread::sleep(Duration::from_millis(10));
    }
    relay.send("\"StopLocator\"")?;
    expect(&mut relay, 7, FindStatus::Stopped)?;
    assert!(hid().lines().last() == Some("11 86010200"));
    begin(&mut relay, 8, 0, Tone::Custom, &"a".repeat(64), true)?;
    expect(&mut relay, 8, FindStatus::InvalidClip)?;
    begin(&mut relay, 18, 0, Tone::Custom, &"a".repeat(64), false)?;
    expect(&mut relay, 18, FindStatus::Vibrating)?;
    relay.send("\"StopLocator\"")?;
    expect(&mut relay, 18, FindStatus::Stopped)?;
    begin(&mut relay, 9, 0, Tone::Buzz, "", false)?;
    expect(&mut relay, 9, FindStatus::Vibrating)?;
    set_cursor(&cursor, 11)?;
    expect(&mut relay, 9, FindStatus::Found)?;
    begin(&mut relay, 10, 1, Tone::Ringback, "", false)?;
    expect(&mut relay, 10, FindStatus::Ringing)?;
    set_cursor(&cursor, 12)?;
    expect(&mut relay, 10, FindStatus::Disconnected)?;
    assert_eq!(hid().lines().last(), Some("12 85020dfa"));
    begin(&mut relay, 11, 1, Tone::Ring, "", false)?;
    expect(&mut relay, 11, FindStatus::Disconnected)?;
    begin(&mut relay, 12, 0, Tone::Ring, "", false)?;
    expect(&mut relay, 12, FindStatus::Ringing)?;
    assert!(relay.close_and_wait(PHASE)?.success());
    assert_eq!(hid().lines().last(), Some("11 82020000"));
    assert!(!hid().contains("21 "));
    assert!(!store.directory().join("preferences.json").exists());
    assert!(!relay.dump().contains(&id));
    Ok(())
}

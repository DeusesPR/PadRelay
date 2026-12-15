use super::*;
use padrelay::{
    feedback,
    locator::Level,
    profiles::Store,
    relay::{Audition, Edge, FindStatus, Notice, Request},
    sounds::{Event, Selection, Settings},
};

const STEAM: u64 = 1 << 10;
const START: &str = "86020208";
const STOP: &str = "86010200";

// A different analog value on every poll makes even a one-millisecond
// advance visible without setting either a game output or the test clock
// to the speed of the host.
struct Session {
    relay: Relay,
    root: PathBuf,
    points: Vec<u64>,
    next: usize,
    _tmp: tempfile::TempDir,
}

impl Session {
    fn new(steps: &[(u64, &str)]) -> Result<Self, String> {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        compile_fixture(&root)?;
        let mut script = String::new();
        for (index, (ms, step)) in steps.iter().enumerate() {
            script += &format!(
                "poll {}\n{step}\nstate 11 axis 0 {index}\nend\n",
                ms * 1_000_000
            );
        }
        let mut relay = spawn_script(&root, &[], &script)?;
        wait_line(&mut relay, "first pad", |s| {
            has_number(s, "time_ms", steps[0].0)
        })?;
        Ok(Self {
            relay,
            root,
            points: steps.iter().map(|(ms, _)| *ms).collect(),
            next: 1,
            _tmp: tmp,
        })
    }

    fn send(&mut self, command: Request) -> Result<(), String> {
        self.relay.send(&serde_json::to_string(&command).unwrap())
    }

    fn step(&mut self) -> Result<Vec<Edge>, String> {
        let time = self.points[self.next];
        set_cursor(&self.root.join("session.cursor"), self.next)?;
        self.next += 1;
        let line = wait_line(&mut self.relay, "input change", |s| {
            has_number(s, "time_ms", time)
        })?;
        let Notice::Input(_, edges) = serde_json::from_str(&line).unwrap() else {
            panic!()
        };
        Ok(edges)
    }

    fn notice(&mut self, message: Notice) -> Result<(), String> {
        let expected = serde_json::to_string(&message).unwrap();
        wait_line(&mut self.relay, &expected, |line| line == expected)?;
        Ok(())
    }

    fn packets(&self, id: u32) -> Vec<String> {
        let prefix = format!("{id} ");
        fs::read_to_string(self.root.join("session.hid"))
            .unwrap_or_default()
            .lines()
            .filter_map(|s| s.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }

    fn packet(&self, id: u32, prefix: &str, count: usize) -> Result<(), String> {
        let start = Instant::now();
        while self
            .packets(id)
            .iter()
            .filter(|p| p.starts_with(prefix))
            .count()
            < count
        {
            if start.elapsed() > PHASE {
                return Err(format!("missing {prefix} on pad {id}"));
            }
            thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        assert!(self.relay.close_and_wait(PHASE)?.success());
        assert_no_private_paths(&self.relay.dump(), &self.root)?;
        let trace = fs::read_to_string(self.root.join("session.hid")).unwrap();
        for line in trace.lines() {
            let (_, bytes) = line.split_once(' ').unwrap();
            // No feature requests, writes to flash, or settings operations.
            if bytes.starts_with("88") {
                assert_eq!(bytes.len(), 128);
                assert!((1..=31).contains(&u8::from_str_radix(&bytes[2..4], 16).unwrap()));
            } else {
                assert!(
                    matches!(bytes, START | "86020209" | "8602020b" | STOP),
                    "{bytes}"
                );
            }
        }
        Ok(())
    }
}

fn audition(ticket: u32, slot: usize, product: u16, sound: &str, draft: bool) -> Request {
    Request::PreviewSound(Audition {
        ticket,
        slot,
        id: 11 + slot as u32,
        product,
        selection: Selection {
            sound: sound.into(),
            level: Level::Normal,
            draft,
            goodbye: false,
        },
    })
}

#[test]
fn optional_sounds_do_not_consume_buttons_or_play_for_an_existing_connection() -> Result<(), String>
{
    let mut s = Session::new(&[
        (1000, "add 11 0x28de 0x1302\nstate 11 path first"),
        (1500, ""),
        (1800, "add 12 0x28de 0x1304\nstate 12 path puck"),
        (2249, ""),
        (2250, ""),
        (2300, "button 12 5 1 2280000000\nbutton 12 5 0 2290000000"),
        (2500, "button 11 5 1 2500000000"),
        (5499, ""),
        (5500, ""),
        (5600, "button 11 5 0 5580000000\nbutton 11 5 1 5590000000"),
        (5700, "button 11 5 0 5680000000"),
        (6000, "button 11 5 1 6000000000"),
        (9000, ""),
        (9100, "remove 12"),
        (9550, ""),
    ])?;
    let mut settings = Settings::default();
    for c in &mut settings.events {
        c.enabled = true;
    }
    s.send(Request::SoundCues(Box::new(settings.events)))?;
    // Pause acts as a command barrier for the configuration on the pipe.
    s.send(Request::Pause)?;
    wait_line(&mut s.relay, "configuration", |line| {
        line.contains("\"Editing\"")
    })?;
    s.step()?;
    s.step()?;
    s.step()?;
    assert!(s.packets(11).is_empty() && s.packets(12).is_empty());
    s.step()?;
    s.packet(12, "86020209", 1)?;
    s.packet(12, "88", 1)?;
    let edges = s.step()?;
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.slot == 1)
            .map(|e| e.frame.buttons & STEAM)
            .collect::<Vec<_>>(),
        [STEAM, 0]
    );
    s.packet(12, STOP, 1)?;
    let edges = s.step()?;
    assert!(
        edges
            .iter()
            .any(|e| e.slot == 0 && e.frame.buttons & STEAM != 0)
    );
    s.step()?;
    assert!(s.packets(11).is_empty());
    s.step()?;
    s.packet(11, START, 1)?;
    s.packet(11, "88", 1)?;
    // Release + re-press in one poll must stop that sound, regardless of
    // the last snapshot. Both guide edges still reach the editor.
    let edges = s.step()?;
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.slot == 0)
            .map(|e| e.frame.buttons & STEAM)
            .collect::<Vec<_>>(),
        [0, STEAM]
    );
    s.packet(11, STOP, 1)?;
    s.step()?;
    s.send(Request::BlockGoodbye(true))?;
    s.step()?;
    s.step()?;
    s.step()?;
    s.step()?;
    s.notice(Notice::Speaker(Event::Disconnect))?;
    assert_eq!(s.packets(11).iter().filter(|p| *p == START).count(), 1);
    assert_eq!(s.packets(12).last().unwrap(), STOP);
    assert!(!s.root.join("PadRelay-Next").exists());
    s.finish()
}

#[test]
fn temporary_clip_preview_is_bound_to_one_pad_and_cannot_survive_replacement() -> Result<(), String>
{
    use FindStatus::{Disconnected, InvalidClip, NoAudio, Ringing, Stopped};
    let mut s = Session::new(&[
        (
            1000,
            "add 11 0x28de 0x1302\nstate 11 path first\nadd 12 0x28de 0x1304\nstate 12 path second\nadd 13 0x28de 0x1302\nstate 13 path third-mismatch\nadd 14 0x28de 0x1302\nstate 14 path fourth-busy",
        ),
        (1100, "button 11 5 1 1050000000\nbutton 11 5 0 1060000000"),
        (
            1200,
            "remove 12\nadd 21 0x28de 0x1304\nstate 21 path replacement",
        ),
    ])?;
    let store = Store::open(&s.root.join("PadRelay-Next"))?;
    let samples: Vec<_> = (0..8000 * 5)
        .map(|i| (9000.0 * (i as f32 * std::f32::consts::TAU * 280.0 / 8000.0).sin()) as i16)
        .collect();
    let (id, guard) = store.stage_sound(&feedback::write_pcm(8000, 1, &samples))?;
    // A product mismatch is rejected without opening any audio endpoint.
    s.send(audition(1, 0, 0x1303, &id, true))?;
    s.notice(Notice::SoundPreview(1, Disconnected))?;
    assert!(s.packets(11).is_empty());
    // Neither another vendor nor a rejected audio stream may receive PCM.
    for (ticket, slot) in [(2, 2), (3, 3)] {
        s.send(audition(ticket, slot, 0x1302, &id, true))?;
        s.notice(Notice::SoundPreview(ticket, Ringing))?;
        s.notice(Notice::SoundPreview(ticket, NoAudio))?;
    }
    assert!(s.packets(13).is_empty());
    assert!(s.packets(14).iter().all(|p| !p.starts_with("88")));
    for (t, slot, product) in [(4, 0, 0x1302), (5, 1, 0x1304)] {
        s.send(audition(t, slot, product, &id, true))?;
        s.notice(Notice::SoundPreview(t, Ringing))?;
        s.packet(11 + slot as u32, "88", 1)?;
    }
    // A complete Steam tap between snapshots stops only the selected pad.
    let edges = s.step()?;
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.slot == 0)
            .map(|e| e.frame.buttons & STEAM)
            .collect::<Vec<_>>(),
        [STEAM, 0]
    );
    s.notice(Notice::SoundPreview(4, Stopped))?;
    assert_eq!(s.packets(11).last().unwrap(), STOP);
    assert_ne!(s.packets(12).last().unwrap(), STOP);
    s.step()?;
    s.notice(Notice::SoundPreview(5, Disconnected))?;
    assert!(s.packets(21).is_empty());
    s.send(audition(6, 1, 0x1304, &id, true))?;
    s.notice(Notice::SoundPreview(6, Disconnected))?;
    s.send(audition(7, 0, 0x1302, &id, true))?;
    s.notice(Notice::SoundPreview(7, Ringing))?;
    s.packet(11, START, 2)?;
    s.send(Request::StopSound)?;
    s.notice(Notice::SoundPreview(7, Stopped))?;
    assert_eq!(s.packets(11).last().unwrap(), STOP);
    drop(guard);
    let before = s.packets(11);
    s.send(audition(8, 0, 0x1302, &id, true))?;
    s.notice(Notice::SoundPreview(8, Ringing))?;
    s.notice(Notice::SoundPreview(8, InvalidClip))?;
    assert_eq!(s.packets(11), before);
    assert!(s.packets(21).is_empty());
    s.finish()
}

#[test]
#[ignore = "streams the full 30 second limit to all four simulated transports in real time"]
fn full_length_clips_finish_on_all_four_transports() -> Result<(), String> {
    let mut s = Session::new(&[(
        1000,
        "add 11 0x28de 0x1302\nstate 11 path wired\n\
         add 12 0x28de 0x1303\nstate 12 path bluetooth\n\
         add 13 0x28de 0x1304\nstate 13 path puck-one\n\
         add 14 0x28de 0x1305\nstate 14 path puck-two",
    )])?;
    let store = Store::open(&s.root.join("PadRelay-Next"))?;
    let samples: Vec<i16> = (0..240_000)
        .map(|i| (12000.0 * (i as f32 * std::f32::consts::TAU * 265.0 / 8000.0).sin()) as i16)
        .collect();
    let (id, _file) = store.stage_sound(&feedback::write_pcm(8000, 1, &samples))?;
    let now = Instant::now();
    for (slot, product) in (0x1302..=0x1305).enumerate() {
        let ticket = 1 + slot as u32;
        s.send(audition(ticket, slot, product, &id, true))?;
        s.notice(Notice::SoundPreview(ticket, FindStatus::Ringing))?;
    }
    // Workers are paced by the host sampling clock. The normal short
    // protocol timeout applies again after the recorded clip has ended.
    thread::sleep(Duration::from_secs(30));
    for slot in 0..4 {
        let ticket = 1 + slot;
        wait_line(&mut s.relay, "end of haptic playback", |line| {
            matches!(serde_json::from_str(line), Ok(Notice::SoundPreview(n, state)) if n == ticket && !state.active())
        })?;
        let reports = s.packets(11 + slot);
        let (start, rate) = match slot {
            0 => (START, 8000),
            1 if !cfg!(windows) => ("8602020b", 1000),
            _ => ("86020209", 4000),
        };
        assert_eq!(reports.first().map(String::as_str), Some(start));
        assert_eq!(reports.last().map(String::as_str), Some(STOP));
        let count: usize = reports[1..reports.len()-1].iter().map(|p| {
            assert!(p.starts_with("88"));
            usize::from_str_radix(&p[2..4], 16).unwrap()
        }).sum();
        println!("Pad {ticket}: {count} frames at {rate} Hz");
        assert_eq!(count, 30 * rate);
        s.notice(Notice::SoundPreview(ticket, FindStatus::Finished))?;
    }
    assert!(now.elapsed() >= Duration::from_secs(30));
    s.finish()
}

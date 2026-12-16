//! A Bluetooth Steam Controller at the Linux UHID boundary. Only reachable
//! inside the guarded diskless QA guest, never linked into the app.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

// linux/uhid.h, packed little-endian structures for x86_64. The kernel
// zero-extends short events. Only serialize the part containing real data.
const CREATE: u32 = 11; // UHID_CREATE2
const INPUT: u32 = 12; // UHID_INPUT2
const GET_REPORT: u32 = 9;
const SET_REPORT: u32 = 13;
const OUTPUT: u32 = 6;
const DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, // gamepad application
    0x06, 0x00, 0xff, 0x15, 0, 0x26, 0xff, 0, 0x75, 8, // vendor data, bytes
    0x85, 0x45, 0x09, 1, 0x95, 63, 0x81, 2, // BLE controller state
    0x85, 0x43, 0x09, 2, 0x95, 63, 0x81, 2, // battery
    0x85, 0x01, 0x09, 3, 0x95, 63, 0xb1, 2, // settings
    0x85, 0x80, 0x09, 4, 0x95, 9, 0x91, 2, // vibration
    0x85, 0x82, 0x09, 5, 0x95, 3, 0x91, 2, // stop a script
    0x85, 0x85, 0x09, 6, 0x95, 3, 0x91, 2, // built-in chime
    0x85, 0x86, 0x09, 7, 0x95, 3, 0x91, 2, // configure stream
    0x85, 0x88, 0x09, 8, 0x95, 63, 0x91, 2, // stereo frames
    0x85, 0x44, 0x09, 9, 0x95, 2, 0x81, 2, // stream feedback
    0xc0,
];

fn publish(mut fd: &File, buf: &[u8]) {
    assert_eq!(fd.write(buf).unwrap(), buf.len());
}

fn requests(
    mut fd: File,
    stop: Arc<AtomicBool>,
    tx: std::sync::mpsc::Sender<(u16, u16)>,
    sounds: std::sync::mpsc::Sender<Vec<u8>>,
) {
    while !stop.load(Ordering::Relaxed) {
        let mut event = [0; 4380];
        match fd.read(&mut event) {
            Ok(n) => assert!(n >= 4),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(e) => panic!("UHID read: {e}"),
        }
        let kind = u32::from_le_bytes(event[..4].try_into().unwrap());
        match kind {
            SET_REPORT | GET_REPORT => {
                let mut reply = [0; 12];
                reply[..4].copy_from_slice(&(kind + 1).to_le_bytes());
                reply[4..8].copy_from_slice(&event[4..8]); // transaction id
                publish(&fd, &reply);
            }
            OUTPUT if event[4] == 0x80 => {
                let read = |offset| u16::from_le_bytes([event[offset], event[offset + 1]]);
                let _ = tx.send((read(8), read(11)));
            }
            OUTPUT => {
                let size = u16::from_le_bytes(event[4100..4102].try_into().unwrap()) as usize;
                assert!((1..=64).contains(&size));
                let _ = sounds.send(event[4..4 + size].to_vec());
            }
            _ => {}
        }
    }
}

struct Controller {
    fd: File,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    motors: Receiver<(u16, u16)>,
    sounds: Receiver<Vec<u8>>,
    seq: u32,
}
impl Controller {
    fn new() -> Self {
        let fd = File::options()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uhid")
            .unwrap();
        let mut create = vec![0; 280 + DESCRIPTOR.len()];
        create[..4].copy_from_slice(&CREATE.to_le_bytes());
        create[4..20].copy_from_slice(b"Steam Controller");
        create[196..213].copy_from_slice(b"00:11:22:33:44:55");
        create[260..262].copy_from_slice(&(DESCRIPTOR.len() as u16).to_le_bytes());
        create[262..264].copy_from_slice(&5u16.to_le_bytes()); // BUS_BLUETOOTH
        create[264..268].copy_from_slice(&0x28deu32.to_le_bytes());
        create[268..272].copy_from_slice(&0x1303u32.to_le_bytes());
        create[272..276].copy_from_slice(&1u32.to_le_bytes());
        create[280..].copy_from_slice(DESCRIPTOR);
        publish(&fd, &create);
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, motors) = channel();
        let (audio, sounds) = channel();
        let reader = fd.try_clone().unwrap();
        let shutdown = Arc::clone(&stop);
        let thread = thread::spawn(move || requests(reader, shutdown, tx, audio));
        let path = until("UHID hidraw", || {
            let name = fs::read_dir("/sys/class/hidraw")
                .ok()?
                .flatten()
                .find(|entry| {
                    fs::read_to_string(entry.path().join("device/uevent"))
                        .is_ok_and(|s| s.contains("HID_ID=0005:000028DE:00001303"))
                })?
                .file_name();
            let path = Path::new("/dev").join(name);
            path.exists().then_some(path)
        });
        chown(&path, Some(1000), Some(1000)).unwrap();
        Self {
            fd,
            stop,
            thread: Some(thread),
            motors,
            sounds,
            seq: 0,
        }
    }

    fn send(&self, packet: [u8; 64]) {
        let mut buf = [0; 70];
        buf[..4].copy_from_slice(&INPUT.to_le_bytes());
        buf[4..6].copy_from_slice(&64u16.to_le_bytes());
        buf[6..].copy_from_slice(&packet);
        publish(&self.fd, &buf);
    }

    fn state(&mut self, buttons: u32, motion: bool) {
        // See TritonMTUNoQuat_t in the pinned SDL steam/controller_structs.h.
        self.seq += 1;
        let mut packet = [0; 64];
        packet[0] = 0x45;
        packet[1] = self.seq as u8;
        packet[2..6].copy_from_slice(&buttons.to_le_bytes());
        packet[30..34].copy_from_slice(&(self.seq * 4032).to_le_bytes());
        if motion {
            for (offset, val) in [
                (6, 16384i16),
                (8, 24576),
                (10, 19000),
                (12, 8000),
                (14, -22000),
                (16, 9000),
                (18, 16384),
                (20, 16384),
                (24, -16384),
                (26, -16384),
                (40, 1024),
                (42, 4096),
                (44, -2048),
            ] {
                packet[offset..offset + 2].copy_from_slice(&val.to_le_bytes());
            }
        }
        self.send(packet);
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
        // Closing the last UHID descriptor disconnects the emulated controller.
    }
}

fn finder(pad: &mut Controller, relay: &mut Relay, id: u32) {
    use padrelay::{
        feedback,
        locator::{Settings, Tone},
        relay::{Find, FindStatus},
    };
    let start = |ticket, sound| {
        Request::Locate(Find {
            ticket,
            slot: 0,
            id,
            product: 0x1303,
            sound,
            preview: ticket == 2,
        })
    };
    let packet = || pad.sounds.recv_timeout(LIMIT).expect("missing HID output");
    relay.send(start(1, Settings::default()));
    relay.wait(|n| matches!(n, Notice::Finder(1, _)));
    assert_eq!(packet(), [0x85, 2, 0x0c, 250]);
    pad.state(1 << 16, false);
    relay.wait(|n| matches!(n, Notice::Finder(1, FindStatus::Found)));
    assert_eq!(pad.sounds.recv_timeout(LIMIT).unwrap(), [0x82, 2, 0, 0]);
    pad.state(0, false);
    // Confirm that creating the output channel never competes with SDL
    // for input. A fresh press must have its normal meaning immediately.
    pad.state(1 << 16, false);
    relay.wait(|n| matches!(n,Notice::Input(s,_) if s.frames[0].is_some_and(|f| f.buttons==1<<10)));
    pad.state(0, false);
    relay.wait(|n| matches!(n,Notice::Input(s,_) if s.frames[0].is_some_and(|f| f.buttons==0)));

    let samples: Vec<_> = (0..800)
        .map(|i| if i % 32 < 16 { 12000 } else { -12000 })
        .collect();
    let wav = feedback::write_pcm(8000, 1, &samples);
    let custom = feedback::sound_id(&wav);
    let store = Store::open(&root().unwrap()).unwrap();
    store.install_sound(&custom, &wav, None).unwrap();
    chown(
        store.sounds_dir().join(format!("{custom}.wav")),
        Some(1000),
        Some(1000),
    )
    .unwrap();
    relay.send(start(
        2,
        Settings {
            tone: Tone::Custom,
            custom,
            ..Default::default()
        },
    ));
    relay.wait(|n| matches!(n, Notice::Finder(2, FindStatus::Ringing)));
    let packet = || pad.sounds.recv_timeout(LIMIT).expect("missing HID audio");
    assert_eq!(packet(), [0x86, 2, 2, 11]);
    for count in [31, 31, 31, 7] {
        let p = packet();
        assert_eq!(p.len(), 64);
        assert_eq!(&p[..2], &[0x88, count]);
        assert_eq!(&p[2..33], &p[33..]);
        assert!(p[2..33].iter().any(|&v| v != 0xff));
    }
    assert_eq!(packet(), [0x86, 1, 2, 0]);
    relay.wait(|n| matches!(n, Notice::Finder(2, FindStatus::Finished)));
    println!(
        "HID phone ring, Steam stop, next press and custom WAV through the real SDL library passed"
    );
}

fn game_client(mut pad: Controller, relay: &Relay, scenario: &str) -> Controller {
    let mut command = if scenario == "baseline" {
        Command::new("/game/game-reader")
    } else {
        let mut launch = Command::new("/steam/padrelay");
        launch.args(["launch", "--", "/game/game-reader"]);
        launch
    };
    if scenario == "allowlist" {
        command.env(
            "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT",
            "0x28de/0x1303,0x045e/0x028e",
        );
    }
    let mut game = command
        .arg(scenario)
        .uid(1000)
        .gid(1000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut messages = BufReader::new(game.stdout.take().unwrap()).lines();
    let mut expect =
        |name: &str| assert_eq!(messages.next().transpose().unwrap().as_deref(), Some(name));
    expect("open");
    pad.state(1, true);
    expect("pressed");
    pad.state(0, false);
    expect("neutral");
    expect("feedback");
    let motors: Vec<_> = pad.motors.try_iter().collect();
    assert!(motors.iter().any(|(x, y)| *x > 0 && *y > 0));
    assert_eq!(motors.last(), Some(&(0, 0)));
    if scenario == "allowlist" {
        drop(pad);
        relay.wait(|n| matches!(n, Notice::Input(s,_) if s.ids == [None;4]));
        expect("vacant");
        devices(PAD, 0);
        pad = Controller::new();
        chown(&devices(PAD, 1)[0], Some(1000), Some(1000)).unwrap();
        writeln!(game.stdin.take().unwrap()).unwrap();
        expect("open");
        pad.state(1, true);
        expect("pressed");
        pad.state(0, false);
    }
    assert!(game.wait().unwrap().success());
    pad
}

pub(super) fn verify(revision: [u8; 32]) {
    println!("Testing a Bluetooth controller over UHID with the packaged SDL driver");
    let mut pad = Controller::new();
    let mut relay = Relay::spawn(Command::new("/steam/padrelay").arg("--relay"));
    let device = std::cell::Cell::new(None);
    relay.wait(|n| {
        if let Notice::Input(s, _) = n {
            device.set(s.ids[0]);
        }
        matches!(n,Notice::Input(s,_) if s.ids[0].is_some() &&
        s.devices[0].connection()=="Bluetooth" && s.devices[0].gyro)
    });
    finder(&mut pad, &mut relay, device.get().unwrap());
    relay.send(Request::Monitor(Some(0)));
    relay.wait(|n| matches!(n, Notice::Timing { slot: 0, .. }));
    let mut battery = [0; 64];
    battery[..3].copy_from_slice(&[0x43, 1, 53]);
    pad.send(battery);
    pad.state(0, false);
    relay.wait(|n| matches!(n, Notice::Input(s,_) if s.frames[0].is_some_and(|f|f.battery==53)));
    println!("Bluetooth transport and 53% discharging status recognized");
    pad.state(0x3776_0190, true);
    relay.wait(|n| {
        let Notice::Input(s, _) = n else { return false };
        let Some(frame) = s.frames[0] else {
            return false;
        };
        if frame.axes[0] != 19000 {
            return false;
        }
        assert_eq!(frame.stick_sensors, 3, "both physical thumb sensors");
        assert_eq!(&frame.axes[..4], &[19000, -8000, -22000, -9000]);
        assert!(frame.axes[4].abs_diff(16384) <= 1 && frame.axes[5].abs_diff(24576) <= 1);
        assert_eq!(frame.pads, [Some((0.75, 0.25)), Some((0.25, 0.75))]);
        assert_eq!(frame.buttons, (0x7f << 15) | (0x3f << 26));
        assert!(frame.gyro_ns.is_some_and(|ns| ns > 0));
        for (v, target) in frame.gyro.iter().zip([1.09083, -2.18166, -4.36332]) {
            assert!((*v - target).abs() < 0.003);
        }
        true
    });
    println!("Both sticks, triggers, paddles, Quick, pad clicks, touches and gyro passed");
    pad.state(0, false);
    relay.wait(|n|matches!(n,Notice::Input(s,_) if s.frames[0].is_some_and(|f|f.buttons==0 && f.axes == [0;6])));
    // Each raw bit should activate exactly the control named by the editor.
    // This catches swapped paddles/clicks even if the combined mask is right.
    // Use the public SDL button mapping as in the earlier releases. The HID
    // driver's internal VIEW/MENU names are inverted: raw 14 is Back, 6 Start.
    for (source, bit) in [
        0, 1, 2, 3, 19, 9, 15, 5, 14, 6, 16, 13, 10, 12, 11, 7, 17, 8, 18, 4, 22, 26, 24, 20, 29,
        28, 25, 21,
    ]
    .into_iter()
    .enumerate()
    {
        let index = if source < 22 { source } else { source + 4 };
        pad.state(1 << bit, false);
        relay.wait(|n| {
            let Notice::Input(s, _) = n else { return false };
            let Some(frame) = s.frames[0] else {
                return false;
            };
            if frame.buttons == 0 {
                return false;
            }
            assert_eq!(frame.buttons, 1 << index, "{}", INPUTS[index]);
            true
        });
        pad.state(0, false);
        relay.wait(
            |n| matches!(n,Notice::Input(s,_) if s.frames[0].is_some_and(|f| f.buttons == 0)),
        );
    }
    println!("22 digital and 6 touch sources agreed with individual raw HID bits");
    relay.send(Request::Play([1, 0, 0, 0], revision));
    relay.wait(|n| matches!(n, Notice::Started));
    let mut xbox = Reader::new(&devices(PAD, 1)[0]);
    pad.state(1, false);
    xbox.event(1, 0x131, 1);
    pad.state(0, false);
    xbox.event(1, 0x131, 0);
    println!("Raw BLE A became Xbox B and returned to neutral");
    xbox.rumble(125, |expected| {
        until("return vibration via HID", || {
            pad.motors.try_iter().any(|m| m == expected).then_some(())
        });
    });
    println!("Delayed game force feedback reached the controller's two HID motors and stopped");
    // Give an ordinary game process the same access as the relay. A raw
    // evdev reader alone would miss SDL opening a second path via hidraw.
    chown(&devices(PAD, 1)[0], Some(1000), Some(1000)).unwrap();
    for scenario in ["baseline", "protected", "allowlist"] {
        pad = game_client(pad, &relay, scenario);
    }
    pad.state(1 << 16, false);
    relay.wait(|n| {
        matches!(
            n,
            Notice::Editing {
                player: Some(0),
                profile: 1,
                ..
            }
        )
    });
    pad.state(0, false);
    drop(pad);
    relay.wait(|n| matches!(n,Notice::Input(s,_) if s.ids==[None;4]));
    devices(PAD, 0);
    println!("Real SDL direct HID checks passed");
}

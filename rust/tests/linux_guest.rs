//! End-to-end relay test for qa/kernel-guest.sh. Scripted SDL for four players
//! and bundled SDL for Steam Input. All evdev and force feedback run on a real kernel
//! with no host devices, filesystem mounts, display or network.
#![cfg(all(target_os = "linux", target_arch = "x86_64", feature = "editor"))]

use padrelay::{
    actions,
    axis::{Axis, Target},
    engine::Binding,
    layout::INPUTS,
    profiles::{Library, Store, root},
    relay::{Notice, Request},
};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{OpenOptionsExt, chown},
        io::AsRawFd,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

#[path = "fixtures/console_guest.rs"]
mod console_guest;

#[path = "fixtures/steam_guest.rs"]
mod steam_guest;
#[path = "fixtures/triton_guest.rs"]
mod triton_guest;
#[path = "fixtures/x11_guest.rs"]
mod x11_guest;
const PAD: &str = "Microsoft X-Box 360 pad";
const DESKTOP: &str = "PadRelay Desktop";
const LIMIT: Duration = Duration::from_secs(6);
const SCRIPT: &str = r#"
poll 1000000000
add 11 0x28de 0x1302
add 12 0x28de 0x1303
add 13 0x28de 0x1302
add 14 0x28de 0x1302
end
poll 2000000000
button 11 0 1 1500000000
button 11 0 0 1508000000
axis 11 0 18000 1700000000
axis 11 4 16384 1800000000
button 12 0 1 1920000000
button 13 2 1 1960000000
button 14 3 1 1980000000
end
poll 3000000000
button 11 17 1 2900000000
end
poll 4000000000
button 11 17 0 3999000000
end
poll 5000000000
button 11 17 1 4900000000
end
poll 6000000000
button 12 17 1 5900000000
end
poll 7000000000
remove 11
end
poll 8000000000
button 12 17 0 7800000000
end
poll 9000000000
add 15 0x28de 0x1302
end
poll 10000000000
button 15 0 1 9950000000
end
poll 11000000000
button 15 5 1 10950000000
end
poll 12000000000
button 15 5 0 11950000000
button 15 0 0 11980000000
end
poll 13000000000
button 15 17 1 12990000000
end
"#;

fn fixture() -> [u8; 32] {
    let mut profiles = Library::default();
    let bind = |name: &str, output: &str, also: Option<&str>| {
        (
            INPUTS.iter().position(|id| *id == name).unwrap(),
            Binding {
                output: actions::index(output).unwrap(),
                also: also.map(|id| actions::index(id).unwrap()).unwrap_or(0),
                ..Binding::default()
            },
        )
    };
    for (input, binding) in [
        bind("l4", "key-65", Some("mouse-left")),
        bind("guide", "open-editor", None),
    ] {
        profiles.default.layout.set_digital(0, input, binding);
    }
    let game = profiles
        .add("Second player", "/relay/example-game".into(), Some(0))
        .unwrap();
    let (a, b) = bind("a", "b", None);
    let layout = &mut profiles.profile_mut(game).unwrap().layout;
    layout.set_digital(0, a, b);
    for source in [5, 6] {
        let mut axis = Axis {
            target: Target::Mouse,
            deadzone: 0,
            sensitivity: 200,
            ..Axis::stock(source)
        };
        if source == 6 {
            // L4 supplies both mapped actions even on a headless desktop.
            axis.activation = "rs-touch+key-65+mouse-left".parse().unwrap();
        }
        layout.set_axis(0, source, axis).unwrap();
    }
    let dir = root().unwrap();
    let mut store = Store::open(&dir).unwrap();
    store.save(&profiles).unwrap();
    // The reader models a game with access to evdev, while PadRelay itself
    // runs as an ordinary account that only needs uinput access.
    for file in [dir.clone(), dir.join("preferences.json")] {
        chown(file, Some(1000), Some(1000)).unwrap();
    }
    store.revision()
}

fn until<T>(label: &str, mut read: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(result) = read() {
            return result;
        }
        assert!(start.elapsed() < LIMIT, "timeout waiting for {label}");
        thread::sleep(Duration::from_millis(3));
    }
}

struct Relay {
    child: Child,
    rx: Receiver<Notice>,
}

impl Relay {
    fn start() -> Self {
        fs::write("/run/game.script", SCRIPT).unwrap();
        fs::write("/run/game.cursor", "0").unwrap();
        Self::spawn(
            Command::new("/relay/padrelay")
                .arg("--relay")
                .env("PADRELAY_SDL_SCRIPT", "/run/game.script")
                .env("PADRELAY_SDL_CURSOR", "/run/game.cursor")
                .env("PADRELAY_SDL_RUMBLE", "/run/game.rumble"),
        )
    }

    fn spawn(command: &mut Command) -> Self {
        let mut child = command
            .uid(1000)
            .gid(1000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, rx) = channel();
        let pipe = child.stdout.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines() {
                let msg = serde_json::from_str::<Notice>(&line.unwrap()).unwrap();
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });
        Self { child, rx }
    }

    fn wait(&self, accepts: impl Fn(&Notice) -> bool) {
        let deadline = Instant::now() + LIMIT;
        loop {
            let msg = self
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            if accepts(&msg) {
                return;
            }
            if let Notice::Error(text) | Notice::Warning(text) = msg {
                panic!("relay reported {text}");
            }
        }
    }

    fn send(&mut self, req: Request) {
        writeln!(
            self.child.stdin.as_mut().unwrap(),
            "{}",
            serde_json::to_string(&req).unwrap()
        )
        .unwrap();
    }

    fn step(&self, index: u64) {
        fs::write("/run/new", index.to_string()).unwrap();
        fs::rename("/run/new", "/run/game.cursor").unwrap();
        if index == 10 {
            self.wait(|n| {
                matches!(
                    n,
                    Notice::Editing {
                        player: Some(0),
                        profile: 0,
                        ..
                    }
                )
            });
        }
        self.wait(|n| matches!(n, Notice::Input(state, _) if state.time_ms >= (index + 1)*1000));
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

fn devices(name: &str, count: usize) -> Vec<PathBuf> {
    until(name, || {
        let mut paths = Vec::new();
        for entry in fs::read_dir("/sys/class/input").unwrap().flatten() {
            let Some(n) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix("event"))
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            if fs::read_to_string(entry.path().join("device/name")).is_ok_and(|s| s.trim() == name)
            {
                paths.push(n);
            }
        }
        paths.sort_unstable();
        if paths.len() != count {
            return None;
        }
        // sysfs can publish the device before devtmpfs has made the node.
        let nodes: Vec<_> = paths
            .into_iter()
            .map(|n| PathBuf::from(format!("/dev/input/event{n}")))
            .collect();
        nodes.iter().all(|node| node.exists()).then_some(nodes)
    })
}

struct Reader(File);

impl Reader {
    fn new(path: &Path) -> Self {
        Self(
            File::options()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path)
                .unwrap(),
        )
    }

    fn event(&mut self, kind: u16, code: u16, value: i32) {
        let label = format!("event {kind}:{code}={value}");
        until(&label, || {
            let mut buf = [0u8; 24];
            match self.0.read(&mut buf) {
                Ok(24) => {
                    let ty = u16::from_ne_bytes(buf[16..18].try_into().unwrap());
                    let id = u16::from_ne_bytes(buf[18..20].try_into().unwrap());
                    let v = i32::from_ne_bytes(buf[20..24].try_into().unwrap());
                    if ty == kind && id == code {
                        assert_eq!(v, value, "{label}");
                        return Some(());
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => (),
                other => panic!("evdev read {label}: {other:?}"),
            }
            None
        });
    }

    fn confirm_held(&self, code: usize) {
        assert!(self.held(code), "key {code} unexpectedly released");
    }

    fn held(&self, code: usize) -> bool {
        // EVIOCGKEY(64) queries the kernel's state, even for shared holds
        // whose first press preceded this reader.
        let mut keys = [0_u8; 64];
        let result = unsafe { libc::ioctl(self.0.as_raw_fd(), 0x80404518, keys.as_mut_ptr()) };
        assert!(result > 0, "EVIOCGKEY: {}", io::Error::last_os_error());
        keys[code / 8] & (1 << (code % 8)) != 0
    }

    fn rumble(&mut self, delay_ms: u16, mut check: impl FnMut((u16, u16))) {
        // Linux x86_64 input.h: EVIOCSFF, EVIOCRMFF, EV_FF and FF_RUMBLE.
        // SAFETY: Linux takes an initialized ff_effect and writes back its id.
        let mut effect: libc::ff_effect = unsafe { std::mem::zeroed() };
        assert_eq!(std::mem::size_of_val(&effect), 48);
        effect.id = -1;
        effect.type_ = 0x50;
        effect.replay.length = 1500;
        effect.replay.delay = delay_ms;
        effect.u[0] = 12000 | (34000 << 16);
        let fd = self.0.as_raw_fd();
        let result = unsafe { libc::ioctl(fd, 0x40304580, &mut effect) };
        assert_eq!(result, 0, "EVIOCSFF: {}", io::Error::last_os_error());
        assert!(effect.id >= 0);
        let mut buf = [0u8; 24];
        buf[16..18].copy_from_slice(&0x15u16.to_ne_bytes());
        buf[18..20].copy_from_slice(&effect.id.to_ne_bytes());
        for (value, expected) in [(1_i32, (12000, 34000)), (0_i32, (0, 0))] {
            buf[20..24].copy_from_slice(&value.to_ne_bytes());
            let sent = Instant::now();
            self.0.write_all(&buf).unwrap();
            check(expected);
            if value != 0 {
                assert!(
                    sent.elapsed() >= Duration::from_millis(delay_ms.into()),
                    "Game rumble started before replay.delay"
                );
            }
        }
        let result = unsafe { libc::ioctl(fd, 0x40044581, i32::from(effect.id)) };
        assert_eq!(result, 0, "EVIOCRMFF: {}", io::Error::last_os_error());
    }
}

#[test]
#[ignore = "only run under systemd in the diskless QA guest"]
fn automatic_systemd_input() {
    if !fs::read_to_string("/proc/cmdline")
        .is_ok_and(|cmd| cmd.split_whitespace().any(|s| s == "padrelay_qa_guest=1"))
    {
        return;
    }
    assert_eq!(root().unwrap(), Path::new("/run/player/PadRelay-Next"));
    assert_eq!(
        fs::read_link("/proc/1/exe").unwrap(),
        Path::new("/lib/systemd/systemd")
    );
    assert_eq!(
        fs::canonicalize("/proc/self/exe").unwrap(),
        Path::new("/bin/verify")
    );
    assert!(devices(PAD, 0).is_empty());
    triton_guest::systemd(fixture());
}

#[test]
#[ignore = "only run in the disposable, isolated QA kernel"]
fn non_root_relay_in_kernel() {
    if !fs::read_to_string("/proc/cmdline")
        .is_ok_and(|cmd| cmd.split_whitespace().any(|s| s == "padrelay_qa_guest=1"))
    {
        return;
    }
    assert_eq!(root().unwrap(), Path::new("/run/PadRelay-Next"));
    assert_eq!(
        fs::read_link("/proc/1/exe").unwrap(),
        Path::new("/bin/busybox")
    );
    assert_eq!(
        fs::canonicalize("/proc/self/exe").unwrap(),
        Path::new("/bin/verify")
    );
    assert!(devices(PAD, 0).is_empty());
    assert!(devices(DESKTOP, 0).is_empty());
    let revision = fixture();
    let mut relay = Relay::start();
    relay.wait(|msg| matches!(msg, Notice::Input(s,_) if s.ids == [Some(11), Some(12), Some(13), Some(14)]));
    assert!(devices(PAD, 0).is_empty());
    let choices = [0, 1, 0, 0];

    // A stale profile and denied access must both leave the editor usable.
    let mut stale = revision;
    stale[0] ^= 0xff;
    relay.send(Request::Play(choices, stale));
    relay.wait(|n| matches!(n, Notice::Error(reason) if reason.contains("changed")));
    assert!(devices(PAD, 0).is_empty());
    chown("/dev/uinput", Some(0), Some(0)).unwrap();
    relay.send(Request::Play(choices, revision));
    relay.wait(|n| matches!(n, Notice::Error(reason) if reason.contains("Check setup")));
    assert!(devices(PAD, 0).is_empty());
    chown("/dev/uinput", Some(1000), Some(1000)).unwrap();
    relay.send(Request::CheckOutput(10));
    relay.wait(|n| matches!(n, Notice::Output(10,r) if !r.playing && r.pads[0].failures > 0 && !r.pads[0].recovered));
    println!("Stale revision and denied permissions returned to editing");
    relay.send(Request::Play(choices, revision));
    relay.wait(|msg| matches!(msg, Notice::Started));
    let paths = devices(PAD, 4);
    let mut pads: Vec<_> = paths.iter().map(|p| Reader::new(p)).collect();
    relay.send(Request::CheckOutput(11));
    relay.wait(|n| matches!(n, Notice::Output(11,r) if r.playing && r.pads.iter().all(|pad| pad.recovered) && r.ready == [true; 4] && !r.desktop_used));
    println!("Four Xbox devices attached as ordinary user, setup shows recovery");
    relay.step(1);
    pads[0].event(1, 0x130, 1);
    pads[0].event(1, 0x130, 0);
    pads[0].event(3, 0, 18000);
    pads[0].event(3, 2, 128);
    pads[1].event(1, 0x131, 1);
    pads[2].event(1, 0x133, 1);
    pads[3].event(1, 0x134, 1);
    println!("Ordered tap, analog travel, independent profile and four simultaneous pads passed");
    pads[1].rumble(0, |(low, high)| {
        let expected = format!("12 {low} {high} ");
        until(&expected, || {
            let log = fs::read_to_string("/run/game.rumble").ok()?;
            log.lines().last()?.starts_with(&expected).then_some(())
        });
    });
    println!("Game rumble uploaded, played, stopped and erased");
    relay.step(2);
    let mut desktop = Reader::new(&devices(DESKTOP, 1)[0]);
    desktop.confirm_held(30);
    desktop.confirm_held(0x110);
    relay.step(3);
    desktop.event(1, 30, 0);
    desktop.event(1, 0x110, 0);
    relay.step(4);
    desktop.event(1, 30, 1);
    desktop.event(1, 0x110, 1);
    relay.step(5);
    relay.step(6);
    assert_eq!(devices(PAD, 3), paths[1..]);
    desktop.confirm_held(30);
    desktop.confirm_held(0x110);
    relay.step(7);
    desktop.event(1, 30, 0);
    desktop.event(1, 0x110, 0);
    pads[1].confirm_held(0x131);
    pads[2].confirm_held(0x133);
    pads[3].confirm_held(0x134);
    println!("Shared desktop keys and mouse, hot unplug and independent holds passed");
    relay.step(8);
    let reconnected = devices(PAD, 4);
    let mut new_reader = Reader::new(
        reconnected
            .iter()
            .find(|p| !paths[1..].contains(p))
            .unwrap(),
    );
    relay.step(9);
    new_reader.event(1, 0x130, 1);
    relay.step(10);
    new_reader.event(1, 0x130, 0);
    pads[1].event(1, 0x131, 0);
    pads[2].event(1, 0x133, 0);
    pads[3].event(1, 0x134, 0);
    relay.step(11);
    relay.send(Request::Play(choices, revision));
    relay.wait(|msg| matches!(msg, Notice::Started));
    relay.step(12);
    desktop.event(1, 30, 1);
    desktop.event(1, 0x110, 1);
    relay.send(Request::Pause);
    relay.wait(|msg| matches!(msg, Notice::Editing { player: None, .. }));
    desktop.event(1, 30, 0);
    desktop.event(1, 0x110, 0);
    assert_eq!(devices(PAD, 4), reconnected);
    relay.send(Request::CheckOutput(12));
    relay.wait(|n| matches!(n, Notice::Output(12,r) if !r.playing && r.desktop_used && r.desktop.failures == 0));
    println!("Reattach, Steam-to-editor, resume and pause-to-neutral passed");
    drop(relay.child.stdin.take());
    assert!(relay.child.wait().unwrap().success());
    assert!(devices(PAD, 0).is_empty());
    assert!(devices(DESKTOP, 0).is_empty());
    console_guest::verify();
    steam_guest::verify(revision);
    if Path::new("/uhid.ko").is_file() {
        triton_guest::verify(revision);
    }
    println!("PadRelay kernel relay checks passed");
}

//! This module is called only by the guarded, diskless Linux guest test.
//! Use the actual evdev → SDL → PadRelay → evdev path, without Steam installed.
use super::*;
use padrelay::input::Source;

const SLOT: &str = "Steam Virtual Gamepad 0";
const INFO: &str = "/run/virtualgamepadinfo.txt";

fn slot() -> File {
    let pad = File::options()
        .read(true)
        .write(true)
        .open("/dev/uinput")
        .unwrap();
    let fd = pad.as_raw_fd();
    let set = |op, value: i32| {
        // SAFETY: UI_SET_EVBIT, UI_SET_KEYBIT and UI_SET_ABSBIT take integer arguments.
        assert_eq!(unsafe { libc::ioctl(fd, op, value) }, 0);
    };
    set(0x40045564, 1);
    set(0x40045564, 3);
    for key in [
        0x130, 0x131, 0x133, 0x134, 0x136, 0x137, 0x13a, 0x13b, 0x13c, 0x13d, 0x13e,
    ] {
        set(0x40045565, key);
    }
    // SAFETY: This kernel ABI struct contains only integer fields and arrays.
    let mut device: libc::uinput_user_dev = unsafe { std::mem::zeroed() };
    device.id = libc::input_id {
        bustype: 3,
        vendor: 0x28de,
        product: 0x11ff,
        version: 1,
    };
    for (dest, b) in device.name.iter_mut().zip(SLOT.bytes()) {
        *dest = b as libc::c_char;
    }
    for axis in [0, 1, 2, 3, 4, 5, 16, 17] {
        set(0x40045567, axis);
        (device.absmin[axis as usize], device.absmax[axis as usize]) = match axis {
            16 | 17 => (-1, 1),
            2 | 5 => (0, 255),
            _ => (-32768, 32767),
        };
    }
    // SAFETY: Linux accepts one complete uinput_user_dev before UI_DEV_CREATE.
    let size = size_of_val(&device);
    assert_eq!(
        unsafe { libc::write(fd, (&raw const device).cast(), size) },
        size as isize
    );
    // SAFETY: UI_DEV_CREATE takes no argument.
    assert_eq!(unsafe { libc::ioctl(fd, 0x5501) }, 0);
    let paths = devices(SLOT, 1);
    chown(&paths[0], Some(1000), Some(1000)).unwrap();
    pad
}

fn press(pad: &File, down: bool) {
    let events = [
        libc::input_event {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            type_: 1,
            code: 0x130,
            value: down.into(),
        },
        libc::input_event {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            type_: 0,
            code: 0,
            value: 0,
        },
    ];
    let size = size_of_val(&events);
    // SAFETY: This contiguous slice contains the EV_KEY and SYN_REPORT records.
    assert_eq!(
        unsafe { libc::write(pad.as_raw_fd(), events.as_ptr().cast(), size) },
        size as isize
    );
}

fn metadata(vendor: u16, product: u16, handle: u32) {
    fs::write("/run/incoming.txt",format!(
        "[slot 0]\nname=Steam Controller\nVID={vendor}\nPID={product}\ntype=xbox360\nhandle={handle}\n"
    )).unwrap();
    // A disconnected controller and its replacement can be published
    // within one second. Deliberately vary only the subsecond timestamp.
    File::open("/run/incoming.txt")
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::new(1_800_000_000, handle * 1000))
        .unwrap();
    fs::rename("/run/incoming.txt", INFO).unwrap();
}

fn run(source: Source) -> Relay {
    let mut command = Command::new("/steam/padrelay");
    command.arg("--relay");
    source.configure(&mut command);
    if source == Source::Steam {
        command.env("SteamVirtualGamepadInfo", INFO);
    }
    Relay::spawn(&mut command)
}

pub(super) fn verify(revision: [u8; 32]) {
    let pad = slot();
    metadata(0x28de, 0x1304, 501);
    {
        let direct = run(Source::Direct);
        direct.wait(|n| matches!(n, Notice::Input(s,_) if s.ids == [None;4]));
    }
    println!("PadRelay input ignored Steam's virtual gamepad");
    metadata(0x045e, 0x028e, 502);
    let mut relay = run(Source::Steam);
    relay.wait(|n| matches!(n, Notice::Input(s,_) if s.ids == [None;4]));
    println!("Steam Input excluded the virtual Xbox identity");
    metadata(0x28de, 0x1304, 503);
    relay.wait(|n| {
        matches!(n, Notice::Input(s,_) if s.ids[0].is_some()
        && s.devices[0].connection() == "Steam Input" && !s.devices[0].puck())
    });
    println!("Bundled SDL resolved late Steam slot metadata");
    press(&pad, true);
    relay.wait(
        |n| matches!(n, Notice::Input(s,_) if s.frames[0].is_some_and(|f| f.buttons & 1 != 0)),
    );
    press(&pad, false);
    relay.wait(
        |n| matches!(n, Notice::Input(s,_) if s.frames[0].is_some_and(|f| f.buttons & 1 == 0)),
    );
    relay.send(Request::Play([1, 0, 0, 0], revision));
    relay.wait(|n| matches!(n, Notice::Started));
    let mut xbox = Reader::new(&devices(PAD, 1)[0]);
    press(&pad, true);
    xbox.event(1, 0x131, 1);
    press(&pad, false);
    xbox.event(1, 0x131, 0);
    println!("Steam A remapped to virtual Xbox B down and up");
    metadata(0x045e, 0x028e, 504);
    relay.wait(|n| matches!(n, Notice::Input(s,_) if s.ids == [None;4]));
    assert!(devices(PAD, 0).is_empty());
    metadata(0x28de, 0x1303, 505);
    relay.wait(|n| matches!(n, Notice::Input(s,_) if s.ids[0].is_some()));
    devices(PAD, 1);
    fs::remove_file(INFO).unwrap();
    relay.wait(|n| matches!(n, Notice::Input(s,_) if s.ids == [None;4]));
    assert!(devices(PAD, 0).is_empty());
    println!("Steam slot deletion released the old virtual output");
    drop(relay);
    drop(pad);
    assert!(devices(SLOT, 0).is_empty());
    println!("Real SDL Steam Input checks passed");
}

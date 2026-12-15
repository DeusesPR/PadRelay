//! File-scripted SDL3 stand-in for PadRelay's gamepad loader.
//!
//! PadRelay resolves the symbols below from `SDL3.dll` (Windows) or
//! `libSDL3.so.0` (Unix) sitting next to the executable. This crate exports
//! that same set and nothing else. It never opens a device node, a display,
//! or a driver. Rumble is appended to a log instead of being played.
//!
//! Compile it with the host `rustc` (the same command the session test uses):
//!
//! ```text
//! rustc --edition 2024 --crate-type cdylib --crate-name sdl3 -C panic=abort -o SDL3.dll fake_sdl.rs
//! rustc --edition 2024 --crate-type cdylib --crate-name sdl3 -C panic=abort -o libSDL3.so.0 fake_sdl.rs
//! ```
//!
//! Place that library next to `padrelay` and write a script before the process
//! starts. The script is read once, inside `SDL_Init`.
//!
//! # Files
//!
//! * `PADRELAY_SDL_SCRIPT` — script path. When unset, `padrelay-sdl.script`
//!   beside the host executable is used (the executable, not this library).
//! * `PADRELAY_SDL_CURSOR` — text file containing the highest poll index that
//!   may be released (`0` releases poll 0). When unset, `<script-stem>.cursor`
//!   is used if that file exists. When neither exists, every poll is released
//!   one `SDL_PollEvent` drain at a time. A missing or partial read keeps the
//!   last value that parsed; it does not jump ahead.
//! * `PADRELAY_SDL_RUMBLE` — rumble log. When unset, `<script-stem>.rumble`.
//!   Each `SDL_RumbleGamepad` appends `id low high duration_ms`.
//!
//! # Script
//!
//! Blank lines and `#` comments are ignored. Integers accept decimal or `0x`
//! hex. `0` and `1` are the only boolean spellings. Poll clocks must increase,
//! and every event stamp must be in `1..=now_ns` for that poll. At most 64
//! polls, 64 events per poll, and 8 gamepad ids. Ids must be non-zero (a null
//! handle means `SDL_OpenGamepad` failed).
//!
//! ```text
//! poll <now_ns>
//! add <id> <vendor> <product>
//! remove <id>
//! button <id> <sdl_button> <0|1> <stamp_ns>
//! axis <id> <sdl_axis> <i16> <stamp_ns>
//! touch <id> <pad> <finger> <0|1> <x> <y> <stamp_ns>
//! capsense <id> <sensor> <0|1> <stamp_ns>
//! gyro <id> <x> <y> <z> <stamp_ns>
//! state <id> button <sdl_button> <0|1>
//! state <id> axis <sdl_axis> <i16>
//! state <id> capsense <sensor> <0|1>
//! state <id> pad <0|1> <0|1> <x> <y>
//! state <id> gyro <x> <y> <z>
//! state <id> power <sdl_power_state> <percent>
//! state <id> touchpads <count>
//! state <id> path <token>
//! state <id> steam <handle>
//! state <id> connected <0|1>
//! end
//! ```
//!
//! `add` / `remove` / `button` / `axis` / `touch` / `capsense` / `gyro` queue
//! SDL events. `button`, `axis`, `capsense`, and `gyro` also update the matching
//! getter. `touch` only queues an event; sampled contact comes from `state pad`.
//! `state` changes getters and queues nothing. Getters for a poll are staged
//! before its first event is returned, so `SDL_OpenGamepad` during an `add` in
//! that same poll already observes later `state` lines. Event order is the
//! script order. `add` and `remove` timestamps are the poll clock. A new gamepad reports a gyro,
//! two touchpads, battery percent 80, power state 1, and the path sentinel
//! `padrelay-fake-sdl-private-path` until a `state` line changes those fields.
//!
//! `SDL_GetTicksNS` returns the clock of the next poll that the cursor already
//! allows, otherwise the clock of the poll that was last served. A poll's
//! events are held until that clock has been returned, so a process that
//! samples `SDL_GetTicksNS` and then drains `SDL_PollEvent` sees the same
//! poll. Stamps stay distinct when they fall between the previous poll clock
//! and this one. Whole milliseconds are the easiest way to match `time_ms`.
//! PadRelay drops a gyro sample whose event timestamp is 60ms or more behind
//! `SDL_GetTicksNS`; keep a motion sample inside that window.
//!
//! One poll is served per `SDL_PollEvent` drain. Further drains at the same
//! cursor repeat no events and leave getters unchanged. Hints passed to
//! `SDL_SetHint` are accepted and ignored. `SDL_free` releases only buffers
//! from `SDL_GetGamepads`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{CString, c_char, c_int, c_void};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};

const SENTINEL_PATH: &str = "padrelay-fake-sdl-private-path";
const MAX_POLLS: usize = 64;
const MAX_EVENTS: usize = 64;
const MAX_PADS: usize = 8;

// Layout copied from `SdlGamepad*Event` in `src/input.rs`. PadRelay reads the
// 128-byte `SDL_Event` through those structs, so the bytes below have to match
// that Rust layout rather than a separately padded C header.
#[repr(C)]
#[derive(Clone, Copy)]
struct AxisEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    axis: u8,
    padding1: u8,
    padding2: u8,
    padding3: u8,
    value: i16,
    padding4: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ButtonEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    button: u8,
    down: bool,
    padding1: u8,
    padding2: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TouchEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    touchpad: i32,
    finger: i32,
    x: f32,
    y: f32,
    pressure: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SensorEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    sensor: i32,
    data: [f32; 3],
    sensor_timestamp: u64,
}

const _: () = assert!(std::mem::offset_of!(SensorEvent, sensor_timestamp) == 40);
const _: () = assert!(std::mem::offset_of!(SensorEvent, data) == 24);
const _: () = assert!(std::mem::offset_of!(AxisEvent, value) == 24);
const _: () = assert!(std::mem::offset_of!(ButtonEvent, button) == 20);

#[repr(C)]
#[derive(Clone, Copy)]
struct CapEvent {
    type_: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    capsense: u8,
    down: bool,
    padding1: u8,
    padding2: u8,
}

fn pack<T: Copy>(value: T) -> [u8; 128] {
    let mut bytes = [0u8; 128];
    let size = std::mem::size_of::<T>();
    assert!(size <= 128);
    unsafe {
        ptr::copy_nonoverlapping((&raw const value).cast::<u8>(), bytes.as_mut_ptr(), size);
    }
    bytes
}

#[derive(Clone)]
enum Cmd {
    Add {
        id: u32,
        vendor: u16,
        product: u16,
    },
    Remove {
        id: u32,
    },
    Button {
        id: u32,
        button: u8,
        down: bool,
        stamp: u64,
    },
    Axis {
        id: u32,
        axis: u8,
        value: i16,
        stamp: u64,
    },
    Touch {
        id: u32,
        pad: i32,
        finger: i32,
        down: bool,
        x: f32,
        y: f32,
        stamp: u64,
    },
    Cap {
        id: u32,
        sensor: u8,
        down: bool,
        stamp: u64,
    },
    Gyro {
        id: u32,
        data: [f32; 3],
        stamp: u64,
    },
    ButtonState {
        id: u32,
        button: u8,
        down: bool,
    },
    AxisState {
        id: u32,
        axis: u8,
        value: i16,
    },
    CapState {
        id: u32,
        sensor: u8,
        down: bool,
    },
    PadState {
        id: u32,
        pad: usize,
        down: bool,
        x: f32,
        y: f32,
    },
    GyroState {
        id: u32,
        data: [f32; 3],
    },
    Power {
        id: u32,
        state: i32,
        percent: i32,
    },
    Touchpads {
        id: u32,
        count: i32,
    },
    Path {
        id: u32,
        path: String,
    },
    Steam {
        id: u32,
        handle: u64,
    },
    Connected {
        id: u32,
        connected: bool,
    },
}

struct Poll {
    now_ns: u64,
    cmds: Vec<Cmd>,
}

struct Device {
    steam: u64,
    vendor: u16,
    product: u16,
    connected: bool,
    buttons: [bool; 32],
    axes: [i16; 6],
    caps: [bool; 4],
    power_state: i32,
    percent: i32,
    touchpads: i32,
    pads: [(bool, f32, f32); 2],
    has_gyro: bool,
    gyro_enabled: bool,
    gyro: [f32; 3],
    path: CString,
}

impl Device {
    fn new(vendor: u16, product: u16) -> Self {
        Self {
            vendor,
            product,
            steam: 0,
            connected: true,
            buttons: [false; 32],
            axes: [0; 6],
            caps: [false; 4],
            power_state: 1,
            percent: 80,
            touchpads: 2,
            pads: [(false, 0.0, 0.0); 2],
            has_gyro: true,
            gyro_enabled: false,
            gyro: [0.0; 3],
            path: CString::new(SENTINEL_PATH).expect("sentinel has no NUL"),
        }
    }
}

struct World {
    polls: Vec<Poll>,
    next_poll: usize,
    served: bool,
    queue: VecDeque<[u8; 128]>,
    now_ns: u64,
    advertised: Option<usize>,
    devices: BTreeMap<u32, Device>,
    allocs: Vec<Box<[u32]>>,
    cursor_path: Option<PathBuf>,
    cursor_cache: usize,
    rumble_path: PathBuf,
    hid_log: Option<Arc<Mutex<fs::File>>>,
}

static WORLD: Mutex<Option<World>> = Mutex::new(None);
static ERROR: AtomicPtr<c_char> = AtomicPtr::new(ptr::null_mut());

fn with_world<T>(f: impl FnOnce(&mut World) -> T) -> Option<T> {
    let mut guard = WORLD.lock().unwrap_or_else(|err| err.into_inner());
    guard.as_mut().map(f)
}

fn set_error(msg: &str) {
    let bytes: Vec<u8> = msg
        .bytes()
        .filter(|byte| *byte != 0 && *byte != b'\n')
        .chain([0])
        .collect();
    let Ok(text) = CString::from_vec_with_nul(bytes) else {
        return;
    };
    let raw = text.into_raw();
    let prev = ERROR.swap(raw, Ordering::AcqRel);
    if !prev.is_null() {
        drop(unsafe { CString::from_raw(prev) });
    }
}

fn script_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("PADRELAY_SDL_SCRIPT") {
        return Ok(PathBuf::from(path));
    }
    let exe = std::env::current_exe().map_err(|_| "could not locate the host executable")?;
    Ok(exe.with_file_name("padrelay-sdl.script"))
}

fn read_cursor(path: &Path) -> Option<usize> {
    let text = fs::read_to_string(path).ok()?;
    text.trim().parse().ok()
}

fn cursor_source(script: &Path) -> (Option<PathBuf>, usize) {
    if let Some(path) = std::env::var_os("PADRELAY_SDL_CURSOR") {
        let path = PathBuf::from(path);
        return (Some(path.clone()), read_cursor(&path).unwrap_or(0));
    }
    let beside = script.with_extension("cursor");
    if beside.exists() {
        (Some(beside.clone()), read_cursor(&beside).unwrap_or(0))
    } else {
        (None, usize::MAX)
    }
}

fn rumble_path(script: &Path) -> PathBuf {
    std::env::var_os("PADRELAY_SDL_RUMBLE")
        .map(PathBuf::from)
        .unwrap_or_else(|| script.with_extension("rumble"))
}

fn parse_i64(token: &str) -> Option<i64> {
    if let Some(hex) = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
    {
        i64::from_str_radix(hex, 16).ok()
    } else {
        token.parse().ok()
    }
}

fn parse_u32(token: &str) -> Option<u32> {
    parse_i64(token).and_then(|value| u32::try_from(value).ok())
}

fn parse_u16(token: &str) -> Option<u16> {
    parse_i64(token).and_then(|value| u16::try_from(value).ok())
}

fn parse_bit(token: &str) -> Option<bool> {
    match token {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn need<'a>(parts: &'a [&str], count: usize, line: usize) -> Result<&'a [&'a str], String> {
    if parts.len() == count {
        Ok(parts)
    } else {
        Err(format!(
            "fake SDL script line {line}: expected {count} fields"
        ))
    }
}

fn parse_script(text: &str) -> Result<Vec<Poll>, String> {
    let mut polls = Vec::new();
    let mut current: Option<Poll> = None;
    let mut live = BTreeSet::new();
    let mut events = 0usize;
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.len() > 512 {
            return Err(format!("fake SDL script line {line_no}: line is too long"));
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        let err = |msg: String| format!("fake SDL script line {line_no}: {msg}");
        match parts.first().copied() {
            Some("poll") => {
                let parts = need(&parts, 2, line_no)?;
                if current.is_some() {
                    return Err(err("poll started before the previous poll ended".into()));
                }
                let now_ns = parse_i64(parts[1])
                    .and_then(|value| u64::try_from(value).ok())
                    .filter(|now| *now > 0)
                    .ok_or_else(|| err("poll clock must be a positive integer".into()))?;
                if polls
                    .last()
                    .is_some_and(|poll: &Poll| now_ns <= poll.now_ns)
                {
                    return Err(err("poll clocks must increase".into()));
                }
                events = 0;
                current = Some(Poll {
                    now_ns,
                    cmds: Vec::new(),
                });
            }
            Some("end") => {
                need(&parts, 1, line_no)?;
                let Some(poll) = current.take() else {
                    return Err(err("`end` outside a poll".into()));
                };
                polls.push(poll);
                if polls.len() > MAX_POLLS {
                    return Err(err(format!("at most {MAX_POLLS} polls")));
                }
            }
            Some(command) => {
                let Some(poll) = current.as_mut() else {
                    return Err(err(format!("`{command}` is outside a poll")));
                };
                let cmd = parse_command(&parts, line_no, poll.now_ns, &mut live, &mut events)?;
                poll.cmds.push(cmd);
            }
            None => {}
        }
    }
    if current.is_some() {
        return Err("fake SDL script ended inside a poll".into());
    }
    if polls.is_empty() {
        return Err("fake SDL script has no polls".into());
    }
    Ok(polls)
}

fn parse_command(
    parts: &[&str],
    line: usize,
    now_ns: u64,
    live: &mut BTreeSet<u32>,
    events: &mut usize,
) -> Result<Cmd, String> {
    let fail = |msg: String| format!("fake SDL script line {line}: {msg}");
    let id = |token: &str| {
        parse_u32(token)
            .filter(|id| *id != 0)
            .ok_or_else(|| format!("fake SDL script line {line}: id must be a non-zero integer"))
    };
    let stamp = |token: &str| -> Result<u64, String> {
        let value = parse_i64(token)
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| format!("fake SDL script line {line}: bad timestamp"))?;
        if value == 0 || value > now_ns {
            return Err(format!(
                "fake SDL script line {line}: timestamp must be inside 1..=poll clock"
            ));
        }
        Ok(value)
    };
    let mut event = || -> Result<(), String> {
        *events += 1;
        if *events > MAX_EVENTS {
            Err(format!(
                "fake SDL script line {line}: at most {MAX_EVENTS} events per poll"
            ))
        } else {
            Ok(())
        }
    };
    let require_live = |live: &BTreeSet<u32>, id: u32| -> Result<(), String> {
        if live.contains(&id) {
            Ok(())
        } else {
            Err(fail(format!("id {id} is not connected")))
        }
    };
    match parts.first().copied() {
        Some("add") => {
            let parts = need(parts, 4, line)?;
            let id = id(parts[1])?;
            let vendor = parse_u16(parts[2])
                .ok_or_else(|| format!("fake SDL script line {line}: vendor must fit in u16"))?;
            let product = parse_u16(parts[3])
                .ok_or_else(|| format!("fake SDL script line {line}: product must fit in u16"))?;
            if !live.insert(id) {
                return Err(fail(format!("id {id} is already connected")));
            }
            if live.len() > MAX_PADS {
                return Err(fail(format!("at most {MAX_PADS} gamepads")));
            }
            event()?;
            Ok(Cmd::Add {
                id,
                vendor,
                product,
            })
        }
        Some("remove") => {
            let parts = need(parts, 2, line)?;
            let id = id(parts[1])?;
            if !live.remove(&id) {
                return Err(fail(format!("id {id} is not connected")));
            }
            event()?;
            Ok(Cmd::Remove { id })
        }
        Some("button") => {
            let parts = need(parts, 5, line)?;
            let id = id(parts[1])?;
            require_live(live, id)?;
            let button = parse_u32(parts[2])
                .filter(|button| *button < 32)
                .ok_or_else(|| format!("fake SDL script line {line}: button must be 0..=31"))?
                as u8;
            let down = parse_bit(parts[3])
                .ok_or_else(|| format!("fake SDL script line {line}: down must be 0 or 1"))?;
            event()?;
            Ok(Cmd::Button {
                id,
                button,
                down,
                stamp: stamp(parts[4])?,
            })
        }
        Some("axis") => {
            let parts = need(parts, 5, line)?;
            let id = id(parts[1])?;
            require_live(live, id)?;
            let axis = parse_u32(parts[2])
                .filter(|axis| *axis < 6)
                .ok_or_else(|| format!("fake SDL script line {line}: axis must be 0..=5"))?
                as u8;
            let value = parse_i64(parts[3])
                .and_then(|value| i16::try_from(value).ok())
                .ok_or_else(|| {
                    format!("fake SDL script line {line}: axis value must fit in i16")
                })?;
            event()?;
            Ok(Cmd::Axis {
                id,
                axis,
                value,
                stamp: stamp(parts[4])?,
            })
        }
        Some("touch") => {
            let parts = need(parts, 8, line)?;
            let id = id(parts[1])?;
            require_live(live, id)?;
            let pad = parse_i64(parts[2])
                .and_then(|value| i32::try_from(value).ok())
                .ok_or_else(|| format!("fake SDL script line {line}: bad touchpad"))?;
            let finger = parse_i64(parts[3])
                .and_then(|value| i32::try_from(value).ok())
                .ok_or_else(|| format!("fake SDL script line {line}: bad finger"))?;
            let down = parse_bit(parts[4])
                .ok_or_else(|| format!("fake SDL script line {line}: down must be 0 or 1"))?;
            let x = parts[5]
                .parse::<f32>()
                .map_err(|_| format!("fake SDL script line {line}: bad x"))?;
            let y = parts[6]
                .parse::<f32>()
                .map_err(|_| format!("fake SDL script line {line}: bad y"))?;
            event()?;
            Ok(Cmd::Touch {
                id,
                pad,
                finger,
                down,
                x,
                y,
                stamp: stamp(parts[7])?,
            })
        }
        Some("capsense") => {
            let parts = need(parts, 5, line)?;
            let id = id(parts[1])?;
            require_live(live, id)?;
            let sensor = parse_u32(parts[2])
                .filter(|sensor| *sensor < 4)
                .ok_or_else(|| format!("fake SDL script line {line}: sensor must be 0..=3"))?
                as u8;
            let down = parse_bit(parts[3])
                .ok_or_else(|| format!("fake SDL script line {line}: down must be 0 or 1"))?;
            event()?;
            Ok(Cmd::Cap {
                id,
                sensor,
                down,
                stamp: stamp(parts[4])?,
            })
        }
        Some("gyro") => {
            let parts = need(parts, 6, line)?;
            let id = id(parts[1])?;
            require_live(live, id)?;
            let data = parse_gyro(&parts[2..5], line)?;
            event()?;
            Ok(Cmd::Gyro {
                id,
                data,
                stamp: stamp(parts[5])?,
            })
        }
        Some("state") => parse_state(parts, line, live),
        Some(other) => Err(fail(format!("unknown command `{other}`"))),
        None => Err(fail("empty command".into())),
    }
}

fn parse_gyro(parts: &[&str], line: usize) -> Result<[f32; 3], String> {
    let mut data = [0.0; 3];
    for (slot, token) in data.iter_mut().zip(parts) {
        *slot = token
            .parse::<f32>()
            .map_err(|_| format!("fake SDL script line {line}: bad gyro value"))?;
    }
    Ok(data)
}

fn parse_state(parts: &[&str], line: usize, live: &BTreeSet<u32>) -> Result<Cmd, String> {
    if parts.len() < 4 {
        return Err(format!("fake SDL script line {line}: expected more fields"));
    }
    let id = parse_u32(parts[1])
        .filter(|id| *id != 0)
        .ok_or_else(|| format!("fake SDL script line {line}: id must be a non-zero integer"))?;
    if !live.contains(&id) {
        return Err(format!(
            "fake SDL script line {line}: id {id} is not connected"
        ));
    }
    let bad = |what: &str| format!("fake SDL script line {line}: {what}");
    match parts[2] {
        "button" => {
            need(parts, 5, line)?;
            let button = parse_u32(parts[3])
                .filter(|button| *button < 32)
                .ok_or_else(|| bad("button must be 0..=31"))? as u8;
            let down = parse_bit(parts[4]).ok_or_else(|| bad("down must be 0 or 1"))?;
            Ok(Cmd::ButtonState { id, button, down })
        }
        "axis" => {
            need(parts, 5, line)?;
            let axis = parse_u32(parts[3])
                .filter(|axis| *axis < 6)
                .ok_or_else(|| bad("axis must be 0..=5"))? as u8;
            let value = parse_i64(parts[4])
                .and_then(|value| i16::try_from(value).ok())
                .ok_or_else(|| bad("axis value must fit in i16"))?;
            Ok(Cmd::AxisState { id, axis, value })
        }
        "capsense" => {
            need(parts, 5, line)?;
            let sensor = parse_u32(parts[3])
                .filter(|sensor| *sensor < 4)
                .ok_or_else(|| bad("sensor must be 0..=3"))? as u8;
            let down = parse_bit(parts[4]).ok_or_else(|| bad("down must be 0 or 1"))?;
            Ok(Cmd::CapState { id, sensor, down })
        }
        "pad" => {
            need(parts, 7, line)?;
            let pad = parse_u32(parts[3])
                .filter(|pad| *pad < 2)
                .ok_or_else(|| bad("pad must be 0 or 1"))? as usize;
            let down = parse_bit(parts[4]).ok_or_else(|| bad("down must be 0 or 1"))?;
            let x = parts[5].parse::<f32>().map_err(|_| bad("bad x"))?;
            let y = parts[6].parse::<f32>().map_err(|_| bad("bad y"))?;
            Ok(Cmd::PadState {
                id,
                pad,
                down,
                x,
                y,
            })
        }
        "gyro" => {
            need(parts, 6, line)?;
            Ok(Cmd::GyroState {
                id,
                data: parse_gyro(&parts[3..6], line)?,
            })
        }
        "power" => {
            need(parts, 5, line)?;
            let state = parse_i64(parts[3])
                .and_then(|value| i32::try_from(value).ok())
                .ok_or_else(|| bad("bad power state"))?;
            let percent = parse_i64(parts[4])
                .and_then(|value| i32::try_from(value).ok())
                .ok_or_else(|| bad("bad percent"))?;
            Ok(Cmd::Power { id, state, percent })
        }
        "touchpads" => {
            need(parts, 4, line)?;
            let count = parse_i64(parts[3])
                .and_then(|value| i32::try_from(value).ok())
                .filter(|count| *count >= 0)
                .ok_or_else(|| bad("touchpad count must be a non-negative i32"))?;
            Ok(Cmd::Touchpads { id, count })
        }
        "path" => {
            if parts.len() < 4 {
                return Err(bad("path needs a token"));
            }
            let path = parts[3..].join(" ");
            if path.bytes().any(|byte| byte == 0) {
                return Err(bad("path contains NUL"));
            }
            let Ok(_) = CString::new(path.clone()) else {
                return Err(bad("path contains NUL"));
            };
            Ok(Cmd::Path { id, path })
        }
        "steam" => {
            need(parts, 4, line)?;
            let handle = parts[3].parse().map_err(|_| bad("invalid Steam handle"))?;
            Ok(Cmd::Steam { id, handle })
        }
        "connected" => {
            need(parts, 4, line)?;
            let connected = parse_bit(parts[3]).ok_or_else(|| bad("connected must be 0 or 1"))?;
            Ok(Cmd::Connected { id, connected })
        }
        other => Err(bad(&format!("unknown state `{other}`"))),
    }
}

impl World {
    fn open() -> Result<Self, String> {
        let script = script_path()?;
        let text =
            fs::read(&script).map_err(|_| "could not read the fake SDL script".to_string())?;
        if text.len() > 64 * 1024 {
            return Err("fake SDL script is too large".into());
        }
        let text =
            String::from_utf8(text).map_err(|_| "fake SDL script is not UTF-8".to_string())?;
        let polls = parse_script(&text)?;
        let (cursor_path, cursor_cache) = cursor_source(&script);
        let rumble_path = rumble_path(&script);
        fs::File::create(&rumble_path)
            .map_err(|_| "could not create the rumble log".to_string())?;
        Ok(Self {
            polls,
            next_poll: 0,
            served: false,
            queue: VecDeque::new(),
            now_ns: 0,
            advertised: None,
            devices: BTreeMap::new(),
            allocs: Vec::new(),
            cursor_path,
            cursor_cache,
            rumble_path,
            hid_log: None,
        })
    }

    fn cursor(&mut self) -> usize {
        let Some(path) = &self.cursor_path else {
            return self.cursor_cache;
        };
        if let Some(value) = read_cursor(path) {
            self.cursor_cache = value;
        }
        self.cursor_cache
    }

    fn ticks(&mut self) -> u64 {
        if self.served || !self.queue.is_empty() {
            return self.now_ns;
        }
        let cursor = self.cursor();
        if self.next_poll < self.polls.len() && self.next_poll <= cursor {
            self.advertised = Some(self.next_poll);
            self.polls[self.next_poll].now_ns
        } else {
            self.now_ns
        }
    }

    fn poll_event(&mut self) -> Option<[u8; 128]> {
        if let Some(event) = self.queue.pop_front() {
            return Some(event);
        }
        if self.served {
            self.served = false;
            return None;
        }
        if !self.arm() {
            return None;
        }
        self.served = true;
        if let Some(event) = self.queue.pop_front() {
            Some(event)
        } else {
            self.served = false;
            None
        }
    }

    fn arm(&mut self) -> bool {
        if self.advertised != Some(self.next_poll) {
            return false;
        }
        if self.next_poll >= self.polls.len() || self.next_poll > self.cursor() {
            return false;
        }
        let index = self.next_poll;
        self.next_poll += 1;
        let now = self.polls[index].now_ns;
        self.now_ns = now;
        let cmds = self.polls[index].cmds.clone();
        for cmd in cmds {
            self.apply(cmd, now);
        }
        true
    }

    fn apply(&mut self, cmd: Cmd, now: u64) {
        match cmd {
            Cmd::Add {
                id,
                vendor,
                product,
            } => {
                self.devices.insert(id, Device::new(vendor, product));
                self.queue.push_back(pack(DeviceEvent {
                    type_: 0x653,
                    reserved: 0,
                    timestamp: now,
                    which: id,
                }));
            }
            Cmd::Remove { id } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.connected = false;
                }
                self.queue.push_back(pack(DeviceEvent {
                    type_: 0x654,
                    reserved: 0,
                    timestamp: now,
                    which: id,
                }));
            }
            Cmd::Button {
                id,
                button,
                down,
                stamp,
            } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.buttons[usize::from(button)] = down;
                }
                self.queue.push_back(pack(ButtonEvent {
                    type_: if down { 0x651 } else { 0x652 },
                    reserved: 0,
                    timestamp: stamp,
                    which: id,
                    button,
                    down,
                    padding1: 0,
                    padding2: 0,
                }));
            }
            Cmd::Axis {
                id,
                axis,
                value,
                stamp,
            } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.axes[usize::from(axis)] = value;
                }
                self.queue.push_back(pack(AxisEvent {
                    type_: 0x650,
                    reserved: 0,
                    timestamp: stamp,
                    which: id,
                    axis,
                    padding1: 0,
                    padding2: 0,
                    padding3: 0,
                    value,
                    padding4: 0,
                }));
            }
            Cmd::Touch {
                id,
                pad,
                finger,
                down,
                x,
                y,
                stamp,
            } => {
                self.queue.push_back(pack(TouchEvent {
                    type_: if down { 0x656 } else { 0x658 },
                    reserved: 0,
                    timestamp: stamp,
                    which: id,
                    touchpad: pad,
                    finger,
                    x,
                    y,
                    pressure: 0.0,
                }));
            }
            Cmd::Cap {
                id,
                sensor,
                down,
                stamp,
            } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.caps[usize::from(sensor)] = down;
                }
                self.queue.push_back(pack(CapEvent {
                    type_: if down { 0x65C } else { 0x65D },
                    reserved: 0,
                    timestamp: stamp,
                    which: id,
                    capsense: sensor,
                    down,
                    padding1: 0,
                    padding2: 0,
                }));
            }
            Cmd::Gyro { id, data, stamp } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.gyro = data;
                }
                self.queue.push_back(pack(SensorEvent {
                    type_: 0x659,
                    reserved: 0,
                    timestamp: stamp,
                    which: id,
                    sensor: 2,
                    data,
                    sensor_timestamp: stamp,
                }));
            }
            Cmd::ButtonState { id, button, down } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.buttons[usize::from(button)] = down;
                }
            }
            Cmd::AxisState { id, axis, value } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.axes[usize::from(axis)] = value;
                }
            }
            Cmd::CapState { id, sensor, down } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.caps[usize::from(sensor)] = down;
                }
            }
            Cmd::PadState {
                id,
                pad,
                down,
                x,
                y,
            } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.pads[pad] = (down, x, y);
                }
            }
            Cmd::GyroState { id, data } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.gyro = data;
                }
            }
            Cmd::Power { id, state, percent } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.power_state = state;
                    device.percent = percent;
                }
            }
            Cmd::Touchpads { id, count } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.touchpads = count;
                }
            }
            Cmd::Path { id, path } => {
                if let Ok(text) = CString::new(path.clone())
                    && let Some(device) = self.devices.get_mut(&id)
                {
                    device.path = text;
                }
            }
            Cmd::Steam { id, handle } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.steam = handle;
                }
            }
            Cmd::Connected { id, connected } => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.connected = connected;
                }
            }
        }
    }

    fn connected_ids(&self) -> Vec<u32> {
        self.devices
            .iter()
            .filter(|(_, device)| device.connected)
            .map(|(id, _)| *id)
            .collect()
    }

    fn log_rumble(&self, id: u32, low: u16, high: u16, ms: u32) {
        let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.rumble_path)
        else {
            return;
        };
        let _ = writeln!(file, "{id} {low} {high} {ms}");
    }
}

fn handle_id(handle: *mut c_void) -> u32 {
    handle as usize as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_Init(_flags: u32) -> bool {
    // Simulate an unresponsive input library at sign-in. Only the first
    // helper is held, so selecting a source after the timeout can recover.
    if let Some(flag) = std::env::var_os("PADRELAY_SDL_STALL_ONCE")
        && std::fs::File::create_new(flag).is_ok()
    {
        std::thread::sleep(std::time::Duration::from_secs(40));
    }
    match World::open() {
        Ok(world) => {
            *WORLD.lock().unwrap_or_else(|err| err.into_inner()) = Some(world);
            true
        }
        Err(err) => {
            set_error(&err);
            false
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_Quit() {
    with_world(|world| world.queue.clear());
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetError() -> *const c_char {
    let ptr = ERROR.load(Ordering::Acquire);
    if ptr.is_null() { c"".as_ptr() } else { ptr }
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_free(ptr: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    let _ = with_world(|world| {
        world
            .allocs
            .retain(|block| block.as_ptr().cast::<c_void>() != ptr);
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_SetHint(_name: *const c_char, _value: *const c_char) -> bool {
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_SetHintWithPriority(
    _name: *const c_char,
    _value: *const c_char,
    _priority: c_int,
) -> bool {
    true
}

/// # Safety
/// `out` is null or points at 128 writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_PollEvent(out: *mut u8) -> bool {
    let Some(bytes) = with_world(|world| world.poll_event()).flatten() else {
        return false;
    };
    if !out.is_null() {
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), out, 128) };
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_UpdateGamepads() {}

/// # Safety
/// `count` is null or points at a writable `c_int`. The returned buffer is
/// freed with `SDL_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_GetGamepads(count: *mut c_int) -> *mut u32 {
    with_world(|world| {
        let ids = world.connected_ids();
        if !count.is_null() {
            unsafe { *count = ids.len() as c_int };
        }
        let mut storage = ids.clone();
        if storage.is_empty() {
            storage.push(0);
        }
        let boxed = storage.into_boxed_slice();
        let ptr = boxed.as_ptr() as *mut u32;
        world.allocs.push(boxed);
        ptr
    })
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetGamepadVendorForID(id: u32) -> u16 {
    with_world(|world| {
        world
            .devices
            .get(&id)
            .map(|device| device.vendor)
            .unwrap_or(0)
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetGamepadProductForID(id: u32) -> u16 {
    with_world(|world| {
        world
            .devices
            .get(&id)
            .map(|device| device.product)
            .unwrap_or(0)
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_OpenGamepad(id: u32) -> *mut c_void {
    with_world(|world| {
        world
            .devices
            .get(&id)
            .is_some_and(|device| device.connected)
            .then_some(id as usize as *mut c_void)
    })
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_CloseGamepad(_handle: *mut c_void) {}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetGamepadSteamHandle(handle: *mut c_void) -> u64 {
    let id = handle_id(handle);
    with_world(|world| world.devices.get(&id).map_or(0, |d| d.steam)).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GamepadConnected(handle: *mut c_void) -> bool {
    let id = handle_id(handle);
    with_world(|world| {
        world
            .devices
            .get(&id)
            .is_some_and(|device| device.connected)
    })
    .unwrap_or(false)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetGamepadButton(handle: *mut c_void, button: c_int) -> bool {
    let id = handle_id(handle);
    with_world(|world| {
        world.devices.get(&id).is_some_and(|device| {
            usize::try_from(button)
                .ok()
                .is_some_and(|index| device.buttons.get(index).copied().unwrap_or(false))
        })
    })
    .unwrap_or(false)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetGamepadAxis(handle: *mut c_void, axis: c_int) -> i16 {
    let id = handle_id(handle);
    with_world(|world| {
        world
            .devices
            .get(&id)
            .and_then(|device| {
                usize::try_from(axis)
                    .ok()
                    .and_then(|index| device.axes.get(index).copied())
            })
            .unwrap_or(0)
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetTicksNS() -> u64 {
    with_world(|world| world.ticks()).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetGamepadPath(handle: *mut c_void) -> *const c_char {
    let id = handle_id(handle);
    with_world(|world| {
        world
            .devices
            .get(&id)
            .map(|device| device.path.as_ptr())
            .unwrap_or(ptr::null())
    })
    .unwrap_or(ptr::null())
}

/// # Safety
/// `percent` is null or points at a writable `c_int`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_GetGamepadPowerInfo(
    handle: *mut c_void,
    percent: *mut c_int,
) -> c_int {
    let id = handle_id(handle);
    with_world(|world| {
        let Some(device) = world.devices.get(&id) else {
            return -1;
        };
        if !percent.is_null() {
            unsafe { *percent = device.percent };
        }
        device.power_state
    })
    .unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetNumGamepadTouchpads(handle: *mut c_void) -> c_int {
    let id = handle_id(handle);
    with_world(|world| {
        world
            .devices
            .get(&id)
            .map(|device| device.touchpads)
            .unwrap_or(0)
    })
    .unwrap_or(0)
}

/// # Safety
/// Each output pointer is null or points at one writable value of its type.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_GetGamepadTouchpadFinger(
    handle: *mut c_void,
    touchpad: c_int,
    finger: c_int,
    down: *mut bool,
    x: *mut f32,
    y: *mut f32,
    pressure: *mut f32,
) -> bool {
    if finger != 0 {
        return false;
    }
    let id = handle_id(handle);
    let Some((pressed, px, py)) = with_world(|world| {
        let device = world.devices.get(&id)?;
        let index = usize::try_from(touchpad).ok()?;
        device.pads.get(index).copied()
    })
    .flatten() else {
        return false;
    };
    unsafe {
        if !down.is_null() {
            *down = pressed;
        }
        if !x.is_null() {
            *x = px;
        }
        if !y.is_null() {
            *y = py;
        }
        if !pressure.is_null() {
            *pressure = if pressed { 1.0 } else { 0.0 };
        }
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GamepadHasSensor(handle: *mut c_void, sensor: c_int) -> bool {
    if sensor != 2 {
        return false;
    }
    let id = handle_id(handle);
    with_world(|world| world.devices.get(&id).is_some_and(|device| device.has_gyro))
        .unwrap_or(false)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_SetGamepadSensorEnabled(
    handle: *mut c_void,
    sensor: c_int,
    enabled: bool,
) -> bool {
    if sensor != 2 {
        return false;
    }
    let id = handle_id(handle);
    with_world(|world| {
        let Some(device) = world.devices.get_mut(&id) else {
            return false;
        };
        if !device.has_gyro {
            return false;
        }
        device.gyro_enabled = enabled;
        true
    })
    .unwrap_or(false)
}

/// # Safety
/// `data` is null or points at `num` writable floats. This writes three floats
/// when `num >= 3`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_GetGamepadSensorData(
    handle: *mut c_void,
    sensor: c_int,
    data: *mut f32,
    num: c_int,
) -> bool {
    if sensor != 2 || data.is_null() || num < 3 {
        return false;
    }
    let id = handle_id(handle);
    let Some(gyro) = with_world(|world| world.devices.get(&id).map(|device| device.gyro)).flatten()
    else {
        return false;
    };
    unsafe { ptr::copy_nonoverlapping(gyro.as_ptr(), data, 3) };
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GamepadHasCapSense(_handle: *mut c_void, sensor: c_int) -> bool {
    (0..4).contains(&sensor)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_GetGamepadCapSense(handle: *mut c_void, sensor: c_int) -> bool {
    let id = handle_id(handle);
    with_world(|world| {
        world.devices.get(&id).is_some_and(|device| {
            usize::try_from(sensor)
                .ok()
                .is_some_and(|index| device.caps.get(index).copied().unwrap_or(false))
        })
    })
    .unwrap_or(false)
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_RumbleGamepad(handle: *mut c_void, low: u16, high: u16, ms: u32) -> bool {
    if handle.is_null() {
        return false;
    }
    let id = handle_id(handle);
    with_world(|world| world.log_rumble(id, low, high, ms)).is_some()
}

// The only supported HID paths are ones installed by this synthetic script.
// Record the endpoint and exact bytes, never open a native HID device.
#[repr(C)]
struct FakeHid {
    path: *const c_char,
    vendor: u16,
    product: u16,
    id: u32,
    reject: bool,
    _path: CString,
    log: Arc<Mutex<fs::File>>,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_hid_open_path(path: *const c_char) -> *mut c_void {
    if path.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: provided by SDL_GetGamepadPath for an open simulated pad.
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    with_world(|world| {
        let Some((&id, pad)) = world
            .devices
            .iter()
            .find(|(_, d)| d.connected && d.path.as_c_str() == path)
        else {
            return ptr::null_mut();
        };
        if path.to_bytes().ends_with(b"-unavailable") {
            return ptr::null_mut();
        }
        let vendor = if path.to_bytes().ends_with(b"-mismatch") {
            0x0001
        } else {
            pad.vendor
        };
        // Keep the device identity valid across scripted detach and reattach.
        // Open the shared trace once. Thousands of synchronous filesystem
        // opens per clip would measure the logging overhead on Windows.
        let owned = pad.path.clone();
        let log = match &world.hid_log {
            Some(log) => log.clone(),
            None => {
                let path = world.rumble_path.with_extension("hid");
                let Ok(file) = fs::OpenOptions::new().append(true).create(true).open(path) else {
                    return ptr::null_mut();
                };
                let log = Arc::new(Mutex::new(file));
                world.hid_log = Some(log.clone());
                log
            }
        };
        Box::into_raw(Box::new(FakeHid {
            path: owned.as_ptr(),
            vendor,
            product: pad.product,
            id,
            reject: path.to_bytes().ends_with(b"-busy"),
            _path: owned,
            log,
        }))
        .cast()
    })
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn SDL_hid_get_device_info(h: *mut c_void) -> *const c_void {
    h
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_hid_write(h: *mut c_void, data: *const u8, len: usize) -> c_int {
    if h.is_null() || data.is_null() || !matches!(len, 4 | 64) {
        return -1;
    }
    // SAFETY: synchronous call using the owned fake handle and byte slice.
    let (pad, bytes) = unsafe { (&*h.cast::<FakeHid>(), std::slice::from_raw_parts(data, len)) };
    // Don't take the input lock. Publish complete trace lines so an editor
    // test can acknowledge a tone while other players are still streaming.
    let mut line = Vec::with_capacity(140);
    write!(line, "{} ", pad.id).unwrap();
    const HEX: &[u8] = b"0123456789abcdef";
    for &byte in bytes {
        line.push(HEX[(byte >> 4) as usize]);
        line.push(HEX[(byte & 15) as usize]);
    }
    line.push(b'\n');
    let Ok(mut file) = pad.log.lock() else {
        return -1;
    };
    file.write_all(&line).map_or(-1, |_| len as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_hid_read_timeout(
    h: *mut c_void,
    dest: *mut u8,
    size: usize,
    timeout: c_int,
) -> c_int {
    if h.is_null() || dest.is_null() || size < 3 || timeout != 0 {
        return -1;
    }
    // SAFETY: caller provides a writable slice of at least three bytes.
    unsafe {
        if (*h.cast::<FakeHid>()).reject {
            ptr::copy_nonoverlapping([0x44u8, 0, 0x40].as_ptr(), dest, 3);
            return 3;
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn SDL_hid_close(h: *mut c_void) -> c_int {
    if h.is_null() {
        return -1;
    }
    // SAFETY: created in SDL_hid_open_path and transferred back once.
    drop(unsafe { Box::from_raw(h.cast::<FakeHid>()) });
    0
}

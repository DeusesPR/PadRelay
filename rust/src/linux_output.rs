use std::io;
use std::mem::{size_of, zeroed};
use std::time::{Duration, Instant};

// Linux input / uinput constants (from <linux/input.h>, <linux/input-event-codes.h>, <linux/uinput.h>).
const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;
const EV_FF: u16 = 0x15;
const EV_UINPUT: u16 = 0x0101;

const SYN_REPORT: u16 = 0x00;

const UI_FF_UPLOAD: u16 = 1;
const UI_FF_ERASE: u16 = 2;

const BUS_USB: u16 = 0x03;

const BTN_A: u16 = 0x130;
const BTN_B: u16 = 0x131;
const BTN_X: u16 = 0x133;
const BTN_Y: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_THUMBL: u16 = 0x13d;
const BTN_THUMBR: u16 = 0x13e;

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

const FF_RUMBLE: u16 = 0x50;
const FF_GAIN: u16 = 0x60;

const UINPUT_MAX_NAME_SIZE: usize = 80;
const FF_EFFECTS_MAX: u32 = 16;
const MAX_FEEDBACK_EVENTS_PER_POLL: usize = 128;

// Xbox 360 wired pad identity (matches Linux kernel xpad driver).
const XBOX360_VENDOR: u16 = 0x045e;
const XBOX360_PRODUCT: u16 = 0x028e;
const XBOX360_VERSION: u16 = 0x0114;
const XBOX360_NAME: &[u8] = b"Microsoft X-Box 360 pad";

// Xbox button bit indices (bit 0 unused; 1..=17 in order:
// a b x y lb rb ls rs back start guide up down left right lt rt).
const BIT_A: u64 = 1 << 1;
const BIT_B: u64 = 1 << 2;
const BIT_X: u64 = 1 << 3;
const BIT_Y: u64 = 1 << 4;
const BIT_LB: u64 = 1 << 5;
const BIT_RB: u64 = 1 << 6;
const BIT_LS: u64 = 1 << 7;
const BIT_RS: u64 = 1 << 8;
const BIT_BACK: u64 = 1 << 9;
const BIT_START: u64 = 1 << 10;
const BIT_GUIDE: u64 = 1 << 11;
const BIT_UP: u64 = 1 << 12;
const BIT_DOWN: u64 = 1 << 13;
const BIT_LEFT: u64 = 1 << 14;
const BIT_RIGHT: u64 = 1 << 15;
const BIT_LT: u64 = 1 << 16;
const BIT_RT: u64 = 1 << 17;

const BUTTON_MAP: [(u64, u16); 11] = [
    (BIT_A, BTN_A),
    (BIT_B, BTN_B),
    (BIT_X, BTN_X),
    (BIT_Y, BTN_Y),
    (BIT_LB, BTN_TL),
    (BIT_RB, BTN_TR),
    (BIT_LS, BTN_THUMBL),
    (BIT_RS, BTN_THUMBR),
    (BIT_BACK, BTN_SELECT),
    (BIT_START, BTN_START),
    (BIT_GUIDE, BTN_MODE),
];

const ALL_AXES: [u16; 8] = [
    ABS_X, ABS_Y, ABS_RX, ABS_RY, ABS_Z, ABS_RZ, ABS_HAT0X, ABS_HAT0Y,
];

// Linux asm-generic ioctl encoding (x86/x86_64/ARM/AArch64/RISC-V).
const IOC_NONE: u32 = 0;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

const fn ioc(dir: u32, ty: u8, nr: u8, size: usize) -> libc::Ioctl {
    (((dir) << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | (nr as u32)) as libc::Ioctl
}

const fn io_cmd(ty: u8, nr: u8) -> libc::Ioctl {
    ioc(IOC_NONE, ty, nr, 0)
}

const fn iow_cmd<T>(ty: u8, nr: u8) -> libc::Ioctl {
    ioc(IOC_WRITE, ty, nr, size_of::<T>())
}

const fn iowr_cmd<T>(ty: u8, nr: u8) -> libc::Ioctl {
    ioc(IOC_READ | IOC_WRITE, ty, nr, size_of::<T>())
}

const UI_DEV_CREATE: libc::Ioctl = io_cmd(b'U', 1);
const UI_DEV_DESTROY: libc::Ioctl = io_cmd(b'U', 2);
const UI_DEV_SETUP: libc::Ioctl = iow_cmd::<UinputSetup>(b'U', 3);
const UI_ABS_SETUP: libc::Ioctl = iow_cmd::<UinputAbsSetup>(b'U', 4);
const UI_SET_EVBIT: libc::Ioctl = iow_cmd::<libc::c_int>(b'U', 100);
const UI_SET_KEYBIT: libc::Ioctl = iow_cmd::<libc::c_int>(b'U', 101);
const UI_SET_ABSBIT: libc::Ioctl = iow_cmd::<libc::c_int>(b'U', 103);
const UI_SET_PHYS: libc::Ioctl = iow_cmd::<*const libc::c_char>(b'U', 108);
const UI_SET_FFBIT: libc::Ioctl = iow_cmd::<libc::c_int>(b'U', 107);
const UI_BEGIN_FF_UPLOAD: libc::Ioctl = iowr_cmd::<UinputFfUpload>(b'U', 200);
const UI_END_FF_UPLOAD: libc::Ioctl = iow_cmd::<UinputFfUpload>(b'U', 201);
const UI_BEGIN_FF_ERASE: libc::Ioctl = iowr_cmd::<UinputFfErase>(b'U', 202);
const UI_END_FF_ERASE: libc::Ioctl = iow_cmd::<UinputFfErase>(b'U', 203);

#[repr(C)]
#[derive(Copy, Clone)]
struct InputEvent {
    time: libc::timeval,
    type_: u16,
    code: u16,
    value: i32,
}

impl std::fmt::Debug for InputEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputEvent")
            .field("tv_sec", &self.time.tv_sec)
            .field("tv_usec", &self.time.tv_usec)
            .field("type_", &self.type_)
            .field("code", &self.code)
            .field("value", &self.value)
            .finish()
    }
}

impl PartialEq for InputEvent {
    fn eq(&self, other: &Self) -> bool {
        self.time.tv_sec == other.time.tv_sec
            && self.time.tv_usec == other.time.tv_usec
            && self.type_ == other.type_
            && self.code == other.code
            && self.value == other.value
    }
}

impl Eq for InputEvent {}

impl InputEvent {
    fn new(type_: u16, code: u16, value: i32) -> Self {
        Self {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            type_,
            code,
            value,
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct InputAbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct UinputSetup {
    id: InputId,
    name: [libc::c_char; UINPUT_MAX_NAME_SIZE],
    ff_effects_max: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct UinputAbsSetup {
    code: u16,
    absinfo: InputAbsInfo,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FfReplay {
    length: u16,
    delay: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FfTrigger {
    button: u16,
    interval: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FfEnvelope {
    attack_length: u16,
    attack_level: u16,
    fade_length: u16,
    fade_level: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FfConstantEffect {
    level: i16,
    envelope: FfEnvelope,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FfRampEffect {
    start_level: i16,
    end_level: i16,
    envelope: FfEnvelope,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FfConditionEffect {
    right_saturation: u16,
    left_saturation: u16,
    right_coeff: i16,
    left_coeff: i16,
    deadband: u16,
    center: i16,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct FfPeriodicEffect {
    waveform: u16,
    period: u16,
    magnitude: i16,
    offset: i16,
    phase: u16,
    envelope: FfEnvelope,
    custom_len: u32,
    custom_data: *mut i16,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FfRumbleEffect {
    strong_magnitude: u16,
    weak_magnitude: u16,
}

#[repr(C)]
#[derive(Copy, Clone)]
union FfEffectUnion {
    constant: FfConstantEffect,
    ramp: FfRampEffect,
    periodic: FfPeriodicEffect,
    condition: [FfConditionEffect; 2],
    rumble: FfRumbleEffect,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct FfEffect {
    type_: u16,
    id: i16,
    direction: u16,
    trigger: FfTrigger,
    replay: FfReplay,
    u: FfEffectUnion,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct UinputFfUpload {
    request_id: u32,
    retval: i32,
    effect: FfEffect,
    old: FfEffect,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct UinputFfErase {
    request_id: u32,
    retval: i32,
    effect_id: u32,
}

trait Backend {
    fn set_bit(&mut self, ioctl_req: libc::Ioctl, bit: u16) -> io::Result<()>;
    fn abs_setup(&mut self, setup: &UinputAbsSetup) -> io::Result<()>;
    fn dev_setup(&mut self, setup: &UinputSetup) -> io::Result<()>;
    fn dev_create(&mut self) -> io::Result<()>;
    fn dev_destroy(&mut self) -> io::Result<()>;
    fn write_events(&mut self, events: &[InputEvent]) -> io::Result<()>;
    fn read_event(&mut self) -> io::Result<Option<InputEvent>>;
    fn begin_ff_upload(&mut self, upload: &mut UinputFfUpload) -> io::Result<()>;
    fn end_ff_upload(&mut self, upload: &UinputFfUpload) -> io::Result<()>;
    fn begin_ff_erase(&mut self, erase: &mut UinputFfErase) -> io::Result<()>;
    fn end_ff_erase(&mut self, erase: &UinputFfErase) -> io::Result<()>;
    fn close(&mut self);
}

struct UinputBackend {
    fd: libc::c_int,
}

impl UinputBackend {
    fn open() -> io::Result<Self> {
        const PATHS: [&[u8]; 2] = [b"/dev/uinput\0", b"/dev/input/uinput\0"];
        let mut last_err = None;
        for path in PATHS {
            let fd = unsafe {
                libc::open(
                    path.as_ptr().cast::<libc::c_char>(),
                    libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            if fd >= 0 {
                return Ok(Self { fd });
            }
            let err = io::Error::last_os_error();
            let raw = err.raw_os_error();
            last_err = Some(err);
            if raw != Some(libc::ENOENT) {
                break;
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::other("failed to open uinput device")))
    }

    fn ioctl_unit(&self, req: libc::Ioctl) -> io::Result<()> {
        loop {
            let rc = unsafe { libc::ioctl(self.fd, req) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
    }

    fn ioctl_int(&self, req: libc::Ioctl, val: libc::c_int) -> io::Result<()> {
        loop {
            let rc = unsafe { libc::ioctl(self.fd, req, val) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
    }

    fn ioctl_ptr<T>(&self, req: libc::Ioctl, ptr: *const T) -> io::Result<()> {
        loop {
            let rc = unsafe { libc::ioctl(self.fd, req, ptr) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
    }

    fn ioctl_mut_ptr<T>(&self, req: libc::Ioctl, ptr: *mut T) -> io::Result<()> {
        loop {
            let rc = unsafe { libc::ioctl(self.fd, req, ptr) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
    }
}

impl Backend for UinputBackend {
    fn set_bit(&mut self, ioctl_req: libc::Ioctl, bit: u16) -> io::Result<()> {
        self.ioctl_int(ioctl_req, libc::c_int::from(bit))
    }

    fn abs_setup(&mut self, setup: &UinputAbsSetup) -> io::Result<()> {
        self.ioctl_ptr(UI_ABS_SETUP, setup)
    }

    fn dev_setup(&mut self, setup: &UinputSetup) -> io::Result<()> {
        self.ioctl_ptr(UI_DEV_SETUP, setup)
    }

    fn dev_create(&mut self) -> io::Result<()> {
        self.ioctl_unit(UI_DEV_CREATE)
    }

    fn dev_destroy(&mut self) -> io::Result<()> {
        if self.fd < 0 {
            return Ok(());
        }
        self.ioctl_unit(UI_DEV_DESTROY)
    }

    fn write_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let total = std::mem::size_of_val(events);
        let bytes = events.as_ptr().cast::<u8>();
        let mut written = 0usize;
        while written < total {
            let rc = unsafe {
                libc::write(
                    self.fd,
                    bytes.add(written).cast::<libc::c_void>(),
                    total - written,
                )
            };
            if rc > 0 {
                written += rc as usize;
                continue;
            }
            if rc == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "short write to uinput",
                ));
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(err);
        }
        Ok(())
    }

    fn read_event(&mut self) -> io::Result<Option<InputEvent>> {
        let mut ev: InputEvent = unsafe { zeroed() };
        let expected = size_of::<InputEvent>();
        loop {
            let rc = unsafe {
                libc::read(
                    self.fd,
                    (&mut ev as *mut InputEvent).cast::<libc::c_void>(),
                    expected,
                )
            };
            if rc < 0 {
                let err = io::Error::last_os_error();
                let raw = err.raw_os_error();
                if raw == Some(libc::EINTR) {
                    continue;
                }
                if raw == Some(libc::EAGAIN) || raw == Some(libc::EWOULDBLOCK) {
                    return Ok(None);
                }
                return Err(err);
            }
            if rc == 0 {
                return Ok(None);
            }
            if (rc as usize) != expected {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "partial input_event read from uinput",
                ));
            }
            return Ok(Some(ev));
        }
    }

    fn begin_ff_upload(&mut self, upload: &mut UinputFfUpload) -> io::Result<()> {
        self.ioctl_mut_ptr(UI_BEGIN_FF_UPLOAD, upload)
    }

    fn end_ff_upload(&mut self, upload: &UinputFfUpload) -> io::Result<()> {
        self.ioctl_ptr(UI_END_FF_UPLOAD, upload)
    }

    fn begin_ff_erase(&mut self, erase: &mut UinputFfErase) -> io::Result<()> {
        self.ioctl_mut_ptr(UI_BEGIN_FF_ERASE, erase)
    }

    fn end_ff_erase(&mut self, erase: &UinputFfErase) -> io::Result<()> {
        self.ioctl_ptr(UI_END_FF_ERASE, erase)
    }

    fn close(&mut self) {
        if self.fd >= 0 {
            let fd = self.fd;
            self.fd = -1;
            let _ = unsafe { libc::close(fd) };
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct RumbleEffect {
    strong: u16,
    weak: u16,
    length_ms: u16,
    delay_ms: u16,
    starts_at: Instant,
    remaining: u32,
}

impl RumbleEffect {
    fn start(&mut self, now: Instant, repeats: u32) {
        self.remaining = repeats;
        self.starts_at = now + Duration::from_millis(self.delay_ms.into());
    }

    /// Linux applies replay.delay before each repetition. Advance past missed
    /// intervals arithmetically so an unusually large play count or a paused
    /// session cannot cause a loop of late pulses.
    fn playing(&mut self, now: Instant) -> bool {
        if self.remaining == 0 || now < self.starts_at {
            return false;
        }
        let elapsed = now.duration_since(self.starts_at).as_millis();
        let length = u128::from(self.length_ms);
        if length == 0 || elapsed < length {
            return true;
        }
        let period = length + u128::from(self.delay_ms);
        let finished = 1 + (elapsed - length) / period;
        if finished >= u128::from(self.remaining) {
            self.remaining = 0;
            return false;
        }
        self.remaining -= finished as u32;
        // Fewer than u32::MAX repetitions of at most two u16 millisecond spans.
        self.starts_at += Duration::from_millis((finished * period) as u64);
        now >= self.starts_at
    }
}

// UI_DEV_CREATE immediately wakes games that watch /dev/input directly.
// Finish configuring the fd first, then let the relay publish the controller
// once its physical-input request has resolved. Only the current state is
// relevant to a newly opened gamepad. Never replay old presses on connect.
#[derive(Clone, Copy)]
enum Publication {
    Prepared(Option<(u64, [i16; 6])>),
    Published,
    #[cfg(test)]
    TestSocket,
}

struct OutputCore<B: Backend> {
    slot: usize,
    backend: B,
    publication: Publication,
    has_submitted: bool,
    last_buttons: [bool; 11],
    last_axes: [i32; 8],
    effects: [Option<RumbleEffect>; FF_EFFECTS_MAX as usize],
    gain: u16,
    last_rumble: (u16, u16),
}

impl<B: Backend> OutputCore<B> {
    #[cfg(test)]
    fn init(slot: usize, backend: B) -> Result<Self, String> {
        let mut core = Self::prepare(slot, backend)?;
        core.publish()?;
        Ok(core)
    }

    fn prepare(slot: usize, mut backend: B) -> Result<Self, String> {
        let setup_res = Self::configure_device(&mut backend);
        if let Err(err) = setup_res {
            backend.close();
            return Err(format!("uinput slot {slot}: {err}"));
        }

        Ok(Self::configured(slot, backend))
    }

    fn configured(slot: usize, backend: B) -> Self {
        Self {
            slot,
            backend,
            publication: Publication::Prepared(None),
            has_submitted: false,
            last_buttons: [false; 11],
            last_axes: [0; 8],
            effects: [None; FF_EFFECTS_MAX as usize],
            gain: u16::MAX,
            last_rumble: (0, 0),
        }
    }

    fn configure_device(backend: &mut B) -> io::Result<()> {
        for ev in [EV_SYN, EV_KEY, EV_ABS, EV_FF] {
            backend.set_bit(UI_SET_EVBIT, ev)?;
        }

        for (_, code) in BUTTON_MAP {
            backend.set_bit(UI_SET_KEYBIT, code)?;
        }

        let abs_specs: [(u16, InputAbsInfo); 8] = [
            (
                ABS_X,
                InputAbsInfo {
                    value: 0,
                    minimum: -32768,
                    maximum: 32767,
                    fuzz: 16,
                    flat: 128,
                    resolution: 0,
                },
            ),
            (
                ABS_Y,
                InputAbsInfo {
                    value: 0,
                    minimum: -32768,
                    maximum: 32767,
                    fuzz: 16,
                    flat: 128,
                    resolution: 0,
                },
            ),
            (
                ABS_RX,
                InputAbsInfo {
                    value: 0,
                    minimum: -32768,
                    maximum: 32767,
                    fuzz: 16,
                    flat: 128,
                    resolution: 0,
                },
            ),
            (
                ABS_RY,
                InputAbsInfo {
                    value: 0,
                    minimum: -32768,
                    maximum: 32767,
                    fuzz: 16,
                    flat: 128,
                    resolution: 0,
                },
            ),
            (
                ABS_Z,
                InputAbsInfo {
                    value: 0,
                    minimum: 0,
                    maximum: 255,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            ),
            (
                ABS_RZ,
                InputAbsInfo {
                    value: 0,
                    minimum: 0,
                    maximum: 255,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            ),
            (
                ABS_HAT0X,
                InputAbsInfo {
                    value: 0,
                    minimum: -1,
                    maximum: 1,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            ),
            (
                ABS_HAT0Y,
                InputAbsInfo {
                    value: 0,
                    minimum: -1,
                    maximum: 1,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            ),
        ];

        for (code, absinfo) in abs_specs {
            backend.set_bit(UI_SET_ABSBIT, code)?;
            backend.abs_setup(&UinputAbsSetup { code, absinfo })?;
        }

        backend.set_bit(UI_SET_FFBIT, FF_RUMBLE)?;
        backend.set_bit(UI_SET_FFBIT, FF_GAIN)?;

        let mut name = [0 as libc::c_char; UINPUT_MAX_NAME_SIZE];
        for (dst, &src) in name.iter_mut().zip(XBOX360_NAME.iter()) {
            *dst = src as libc::c_char;
        }

        let dev_setup = UinputSetup {
            id: InputId {
                bustype: BUS_USB,
                vendor: XBOX360_VENDOR,
                product: XBOX360_PRODUCT,
                version: XBOX360_VERSION,
            },
            name,
            ff_effects_max: FF_EFFECTS_MAX,
        };
        backend.dev_setup(&dev_setup)
    }

    fn publish(&mut self) -> Result<(), String> {
        let Publication::Prepared(report) = self.publication else {
            return Ok(());
        };
        self.backend
            .dev_create()
            .map_err(|err| format!("uinput slot {}: {err}", self.slot))?;
        self.publication = Publication::Published;
        if let Some((buttons, axes)) = report {
            self.submit(buttons, axes)?;
        }
        Ok(())
    }

    fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        if let Publication::Prepared(report) = &mut self.publication {
            *report = Some((buttons, axes));
            return Ok(());
        }
        let mut next_buttons = [false; 11];
        for (i, &(mask, _)) in BUTTON_MAP.iter().enumerate() {
            next_buttons[i] = (buttons & mask) != 0;
        }

        let hat_x = i32::from((buttons & BIT_RIGHT) != 0) - i32::from((buttons & BIT_LEFT) != 0);
        let hat_y = i32::from((buttons & BIT_DOWN) != 0) - i32::from((buttons & BIT_UP) != 0);

        let lt = if (buttons & BIT_LT) != 0 {
            255
        } else {
            scale_trigger(axes[4])
        };
        let rt = if (buttons & BIT_RT) != 0 {
            255
        } else {
            scale_trigger(axes[5])
        };

        let next_axes = [
            i32::from(axes[0]),
            i32::from(axes[1]),
            i32::from(axes[2]),
            i32::from(axes[3]),
            lt,
            rt,
            hat_x,
            hat_y,
        ];

        let mut batch = [InputEvent::new(0, 0, 0); 20];
        let mut len = 0usize;

        for (i, &(_, code)) in BUTTON_MAP.iter().enumerate() {
            if !self.has_submitted || next_buttons[i] != self.last_buttons[i] {
                batch[len] = InputEvent::new(EV_KEY, code, i32::from(next_buttons[i]));
                len += 1;
            }
        }

        for (i, &code) in ALL_AXES.iter().enumerate() {
            if !self.has_submitted || next_axes[i] != self.last_axes[i] {
                batch[len] = InputEvent::new(EV_ABS, code, next_axes[i]);
                len += 1;
            }
        }

        if len == 0 {
            return Ok(());
        }

        batch[len] = InputEvent::new(EV_SYN, SYN_REPORT, 0);
        len += 1;

        self.backend
            .write_events(&batch[..len])
            .map_err(|e| format!("uinput slot {} submit failed: {e}", self.slot))?;

        self.has_submitted = true;
        self.last_buttons = next_buttons;
        self.last_axes = next_axes;
        Ok(())
    }

    fn feedback_at(&mut self, now: Instant) -> Option<(u16, u16)> {
        if matches!(self.publication, Publication::Prepared(_)) {
            return None;
        }
        for _ in 0..MAX_FEEDBACK_EVENTS_PER_POLL {
            match self.backend.read_event() {
                Ok(Some(ev)) => self.handle_feedback_event(ev, now),
                Ok(None) => break,
                Err(_) => break,
            }
        }

        let current = self.compute_rumble(now);
        if current != self.last_rumble {
            self.last_rumble = current;
            Some(current)
        } else {
            None
        }
    }

    fn handle_feedback_event(&mut self, ev: InputEvent, now: Instant) {
        match ev.type_ {
            EV_UINPUT => match ev.code {
                UI_FF_UPLOAD => {
                    let mut upload: UinputFfUpload = unsafe { zeroed() };
                    upload.request_id = ev.value as u32;
                    if self.backend.begin_ff_upload(&mut upload).is_ok() {
                        upload.retval = if upload.effect.type_ != FF_RUMBLE {
                            -libc::ENOSYS
                        } else if let Some(slot) = self.effects.get_mut(upload.effect.id as usize) {
                            // SAFETY: The kernel has set the FF_RUMBLE union tag.
                            let rumble = unsafe { upload.effect.u.rumble };
                            // Replacing a running effect changes the timing of
                            // its current cycle. A finished one stays stopped.
                            let remaining = slot.as_mut().map_or(0, |old| {
                                old.playing(now);
                                old.remaining
                            });
                            let mut next = RumbleEffect {
                                strong: rumble.strong_magnitude,
                                weak: rumble.weak_magnitude,
                                delay_ms: upload.effect.replay.delay,
                                length_ms: upload.effect.replay.length,
                                starts_at: now,
                                remaining: 0,
                            };
                            next.start(now, remaining);
                            *slot = Some(next);
                            0
                        } else {
                            -libc::EINVAL
                        };
                        let _ = self.backend.end_ff_upload(&upload);
                    }
                }
                UI_FF_ERASE => {
                    let mut erase: UinputFfErase = UinputFfErase {
                        request_id: ev.value as u32,
                        retval: 0,
                        effect_id: 0,
                    };
                    if self.backend.begin_ff_erase(&mut erase).is_ok() {
                        if let Some(slot) = self.effects.get_mut(erase.effect_id as usize) {
                            *slot = None;
                        } else {
                            erase.retval = -libc::EINVAL;
                        }
                        let _ = self.backend.end_ff_erase(&erase);
                    }
                }
                _ => {}
            },
            EV_FF => {
                if ev.code == FF_GAIN {
                    self.gain = ev.value.clamp(0, i32::from(u16::MAX)) as u16;
                } else if let Some(Some(effect)) = self.effects.get_mut(ev.code as usize) {
                    effect.start(now, ev.value.max(0) as u32);
                }
            }
            _ => {}
        }
    }

    fn compute_rumble(&mut self, now: Instant) -> (u16, u16) {
        let mut strong = 0u16;
        let mut weak = 0u16;
        for effect in self.effects.iter_mut().flatten() {
            if effect.playing(now) {
                strong = strong.max(effect.strong);
                weak = weak.max(effect.weak);
            }
        }
        (apply_gain(strong, self.gain), apply_gain(weak, self.gain))
    }

    fn emit_neutral(&mut self) {
        let mut batch = [InputEvent::new(0, 0, 0); 20];
        let mut len = 0usize;

        for &(_, code) in &BUTTON_MAP {
            batch[len] = InputEvent::new(EV_KEY, code, 0);
            len += 1;
        }
        for &code in &ALL_AXES {
            batch[len] = InputEvent::new(EV_ABS, code, 0);
            len += 1;
        }
        batch[len] = InputEvent::new(EV_SYN, SYN_REPORT, 0);
        len += 1;

        let _ = self.backend.write_events(&batch[..len]);
        self.last_buttons = [false; 11];
        self.last_axes = [0; 8];
    }
}

impl<B: Backend> Drop for OutputCore<B> {
    fn drop(&mut self) {
        if matches!(self.publication, Publication::Published) {
            self.emit_neutral();
            let _ = self.backend.dev_destroy();
        }
        self.backend.close();
    }
}

fn scale_trigger(axis: i16) -> i32 {
    let clamped = i32::from(axis.max(0)) as u32;
    ((clamped * 255 + 16383) / 32767) as i32
}

fn apply_gain(magnitude: u16, gain: u16) -> u16 {
    if gain == u16::MAX || magnitude == 0 {
        return magnitude;
    }
    ((u32::from(magnitude) * u32::from(gain) + 32767) / u32::from(u16::MAX)) as u16
}

pub struct Output {
    core: OutputCore<UinputBackend>,
}

/// Pass each real evdev write to a private local socket. No device creation,
/// ioctls or desktop input. The reader waits for the entire SYN_REPORT batch.
#[cfg(test)]
pub(crate) fn measurement_pair(slot: usize) -> (Output, impl FnMut() -> Option<bool>) {
    use std::{
        mem::offset_of,
        os::{fd::IntoRawFd, unix::net::UnixDatagram},
        time::Duration,
    };
    let (sender, reader) = UnixDatagram::pair().unwrap();
    reader
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    sender.set_nonblocking(true).unwrap();
    let mut core = OutputCore::configured(
        slot,
        UinputBackend {
            fd: sender.into_raw_fd(),
        },
    );
    // Drop closes the socket without issuing UI_DEV_DESTROY.
    core.publication = Publication::TestSocket;
    (Output { core }, move || {
        const SIZE: usize = size_of::<InputEvent>();
        let mut buf = [0u8; 24 * SIZE];
        let len = reader.recv(&mut buf).unwrap();
        assert!(len >= SIZE && len.is_multiple_of(SIZE));
        let mut state = None;
        for e in buf[..len].as_chunks::<SIZE>().0 {
            let word = |i| u16::from_ne_bytes([e[i], e[i + 1]]);
            let kind = word(offset_of!(InputEvent, type_));
            let code = word(offset_of!(InputEvent, code));
            if kind == EV_KEY && code == BTN_A {
                let start = offset_of!(InputEvent, value);
                state = Some(i32::from_ne_bytes(e[start..start + 4].try_into().unwrap()) != 0);
            }
            if kind == EV_SYN && code == SYN_REPORT {
                return state;
            }
        }
        panic!("Missing SYN_REPORT in test socket");
    })
}

impl Output {
    pub fn new(slot: usize) -> Result<Self, String> {
        let backend = UinputBackend::open().map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied =>
                "Linux denied access to /dev/uinput. Open Settings, then Check everything, for device permissions.".to_owned(),
            io::ErrorKind::NotFound =>
                "Linux has no uinput device. Open Settings, then Check everything, for installation help.".to_owned(),
            _ => format!("Could not open the virtual controller device. {error}"),
        })?;
        // Preserve the same port identity across upgrades and reconnects.
        let ports = [
            c"padrelay-next/port0",
            c"padrelay-next/port1",
            c"padrelay-next/port2",
            c"padrelay-next/port3",
        ];
        if let Some(port) = ports.get(slot) {
            let _ = backend.ioctl_ptr(UI_SET_PHYS, port.as_ptr());
        }
        let core = OutputCore::prepare(slot, backend)?;
        Ok(Self { core })
    }

    pub fn ready(&self) -> bool {
        !matches!(self.core.publication, Publication::Prepared(_))
    }

    pub fn publish(&mut self) -> Result<(), String> {
        self.core.publish()
    }

    pub fn submit(&mut self, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        self.core.submit(buttons, axes)
    }

    pub fn feedback(&mut self) -> Option<(u16, u16)> {
        self.core.feedback_at(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::{BTreeMap, VecDeque};
    use std::mem::{align_of, offset_of};
    use std::rc::Rc;

    #[derive(Default)]
    struct MockState {
        ev_bits: Vec<u16>,
        key_bits: Vec<u16>,
        abs_bits: Vec<u16>,
        ff_bits: Vec<u16>,
        abs_setups: Vec<UinputAbsSetup>,
        dev_setup: Option<UinputSetup>,
        created: bool,
        destroyed: bool,
        closed: bool,
        fail_on_create: bool,
        writes: Vec<Vec<InputEvent>>,
        incoming: VecDeque<InputEvent>,
        pending_uploads: BTreeMap<u32, FfEffect>,
        ended_uploads: Vec<(u32, i32)>,
        pending_erases: BTreeMap<u32, u32>,
        ended_erases: Vec<(u32, i32)>,
    }

    struct MockBackend {
        state: Rc<RefCell<MockState>>,
    }

    impl MockBackend {
        fn new() -> (Self, Rc<RefCell<MockState>>) {
            let state = Rc::new(RefCell::new(MockState::default()));
            (
                Self {
                    state: Rc::clone(&state),
                },
                state,
            )
        }
    }

    impl Backend for MockBackend {
        fn set_bit(&mut self, ioctl_req: libc::Ioctl, bit: u16) -> io::Result<()> {
            let mut st = self.state.borrow_mut();
            match ioctl_req {
                UI_SET_EVBIT => st.ev_bits.push(bit),
                UI_SET_KEYBIT => st.key_bits.push(bit),
                UI_SET_ABSBIT => st.abs_bits.push(bit),
                UI_SET_FFBIT => st.ff_bits.push(bit),
                _ => return Err(io::Error::from_raw_os_error(libc::EINVAL)),
            }
            Ok(())
        }

        fn abs_setup(&mut self, setup: &UinputAbsSetup) -> io::Result<()> {
            self.state.borrow_mut().abs_setups.push(*setup);
            Ok(())
        }

        fn dev_setup(&mut self, setup: &UinputSetup) -> io::Result<()> {
            self.state.borrow_mut().dev_setup = Some(*setup);
            Ok(())
        }

        fn dev_create(&mut self) -> io::Result<()> {
            let mut st = self.state.borrow_mut();
            if st.fail_on_create {
                return Err(io::Error::from_raw_os_error(libc::EPERM));
            }
            st.created = true;
            Ok(())
        }

        fn dev_destroy(&mut self) -> io::Result<()> {
            self.state.borrow_mut().destroyed = true;
            Ok(())
        }

        fn write_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
            self.state.borrow_mut().writes.push(events.to_vec());
            Ok(())
        }

        fn read_event(&mut self) -> io::Result<Option<InputEvent>> {
            Ok(self.state.borrow_mut().incoming.pop_front())
        }

        fn begin_ff_upload(&mut self, upload: &mut UinputFfUpload) -> io::Result<()> {
            let st = self.state.borrow();
            let Some(&effect) = st.pending_uploads.get(&upload.request_id) else {
                return Err(io::Error::from_raw_os_error(libc::ENOENT));
            };
            upload.effect = effect;
            Ok(())
        }

        fn end_ff_upload(&mut self, upload: &UinputFfUpload) -> io::Result<()> {
            self.state
                .borrow_mut()
                .ended_uploads
                .push((upload.request_id, upload.retval));
            Ok(())
        }

        fn begin_ff_erase(&mut self, erase: &mut UinputFfErase) -> io::Result<()> {
            let st = self.state.borrow();
            let Some(&effect_id) = st.pending_erases.get(&erase.request_id) else {
                return Err(io::Error::from_raw_os_error(libc::ENOENT));
            };
            erase.effect_id = effect_id;
            Ok(())
        }

        fn end_ff_erase(&mut self, erase: &UinputFfErase) -> io::Result<()> {
            self.state
                .borrow_mut()
                .ended_erases
                .push((erase.request_id, erase.retval));
            Ok(())
        }

        fn close(&mut self) {
            self.state.borrow_mut().closed = true;
        }
    }

    fn make_rumble_effect(id: i16, strong: u16, weak: u16, length_ms: u16) -> FfEffect {
        let mut eff: FfEffect = unsafe { zeroed() };
        eff.type_ = FF_RUMBLE;
        eff.id = id;
        eff.replay.length = length_ms;
        eff.u.rumble = FfRumbleEffect {
            strong_magnitude: strong,
            weak_magnitude: weak,
        };
        eff
    }

    #[test]
    fn linux_uinput_abi_layouts_and_ioctls() {
        assert_eq!(size_of::<InputId>(), 8);
        assert_eq!(size_of::<InputAbsInfo>(), 24);
        assert_eq!(size_of::<UinputSetup>(), 92);
        assert_eq!(size_of::<UinputAbsSetup>(), 28);
        assert_eq!(size_of::<FfRumbleEffect>(), 4);
        assert_eq!(size_of::<UinputFfErase>(), 12);

        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<InputEvent>(), 24);
            assert_eq!(size_of::<FfEffect>(), 48);
            assert_eq!(align_of::<FfEffect>(), 8);
            assert_eq!(offset_of!(FfEffect, u), 16);
            assert_eq!(size_of::<UinputFfUpload>(), 104);
            assert_eq!(offset_of!(UinputFfUpload, effect), 8);
            assert_eq!(offset_of!(UinputFfUpload, old), 56);

            assert_eq!(UI_DEV_CREATE, 0x5501);
            assert_eq!(UI_DEV_DESTROY, 0x5502);
            assert_eq!(UI_DEV_SETUP, 0x405c_5503);
            assert_eq!(UI_ABS_SETUP, 0x401c_5504);
            assert_eq!(UI_SET_EVBIT, 0x4004_5564);
            assert_eq!(UI_SET_KEYBIT, 0x4004_5565);
            assert_eq!(UI_SET_ABSBIT, 0x4004_5567);
            assert_eq!(UI_SET_FFBIT, 0x4004_556b);
            assert_eq!(UI_BEGIN_FF_UPLOAD, 0xc068_55c8);
            assert_eq!(UI_END_FF_UPLOAD, 0x4068_55c9);
            assert_eq!(UI_BEGIN_FF_ERASE, 0xc00c_55ca);
            assert_eq!(UI_END_FF_ERASE, 0x400c_55cb);
        }
    }

    #[test]
    fn device_setup_and_drop_cleanup() {
        let (backend, state) = MockBackend::new();
        {
            let mut core = OutputCore::init(2, backend).expect("init should succeed");
            {
                let st = state.borrow();
                assert!(st.created);
                assert!(!st.destroyed);
                assert!(!st.closed);
                assert_eq!(st.ev_bits, vec![EV_SYN, EV_KEY, EV_ABS, EV_FF]);
                assert_eq!(st.key_bits.len(), 11);
                assert_eq!(st.abs_bits.len(), 8);
                assert_eq!(st.abs_setups.len(), 8);
                assert_eq!(st.ff_bits, vec![FF_RUMBLE, FF_GAIN]);
                let dev = st.dev_setup.expect("dev_setup recorded");
                assert_eq!(dev.id.bustype, BUS_USB);
                assert_eq!(dev.id.vendor, XBOX360_VENDOR);
                assert_eq!(dev.id.product, XBOX360_PRODUCT);
                assert_eq!(dev.id.version, XBOX360_VERSION);
                assert_eq!(dev.ff_effects_max, FF_EFFECTS_MAX);
            }

            core.submit(BIT_A | BIT_LT, [1000, -2000, 3000, 4000, 0, 16384])
                .expect("submit should succeed");
        }

        let st = state.borrow();
        assert!(st.destroyed, "UI_DEV_DESTROY must run on drop");
        assert!(st.closed, "fd must be closed on drop");

        let last_write = st.writes.last().expect("neutral write must occur on drop");
        assert_eq!(last_write.len(), 20);
        assert_eq!(last_write[19], InputEvent::new(EV_SYN, SYN_REPORT, 0));
        for ev in &last_write[..19] {
            assert_eq!(ev.value, 0, "all neutral events must be 0");
        }
    }

    #[test]
    fn prepared_pad_waits_for_access_and_publishes_only_current_state() {
        let (backend, state) = MockBackend::new();
        let mut core = OutputCore::prepare(2, backend).unwrap();
        core.submit(BIT_A, [32767; 6]).unwrap();
        core.submit(BIT_B, [12000, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(core.feedback_at(Instant::now()), None);
        {
            let st = state.borrow();
            assert!(st.dev_setup.is_some());
            assert!(!st.created);
            assert!(st.writes.is_empty());
        }
        core.publish().unwrap();
        core.publish().unwrap();
        let st = state.borrow();
        assert!(st.created);
        assert_eq!(st.writes.len(), 1);
        let events = &st.writes[0];
        assert!(!events.contains(&InputEvent::new(EV_KEY, BTN_A, 1)));
        assert!(events.contains(&InputEvent::new(EV_KEY, BTN_B, 1)));
        assert!(events.contains(&InputEvent::new(EV_ABS, ABS_X, 12000)));
    }

    #[test]
    fn cancelling_a_prepared_pad_closes_without_announcing_or_sending() {
        let (backend, state) = MockBackend::new();
        let mut core = OutputCore::prepare(0, backend).unwrap();
        core.submit(BIT_B, [0; 6]).unwrap();
        drop(core);
        let st = state.borrow();
        assert!(st.closed);
        assert!(!st.created && !st.destroyed);
        assert!(st.writes.is_empty());
    }

    #[test]
    fn init_failure_closes_backend_without_destroy() {
        let (backend, state) = MockBackend::new();
        state.borrow_mut().fail_on_create = true;
        let err = OutputCore::init(0, backend)
            .err()
            .expect("init must fail when dev_create fails");
        assert!(err.contains("slot 0"));

        let st = state.borrow();
        assert!(!st.created);
        assert!(!st.destroyed);
        assert!(st.closed);
    }

    #[test]
    fn button_bits_axes_dpad_and_triggers_mapping() {
        let (backend, state) = MockBackend::new();
        let mut core = OutputCore::init(0, backend).unwrap();

        // Bit 0 is unused; set bit 0 + A + Y + Guide + Up + Right + RT digital.
        let buttons = 1u64 | BIT_A | BIT_Y | BIT_GUIDE | BIT_UP | BIT_RIGHT | BIT_RT;
        let axes = [-32768, 32767, 1234, -5678, 16384, 0];
        core.submit(buttons, axes).unwrap();

        {
            let st = state.borrow();
            assert_eq!(st.writes.len(), 1);
            let evs = &st.writes[0];
            assert_eq!(evs.last(), Some(&InputEvent::new(EV_SYN, SYN_REPORT, 0)));

            let find = |ty: u16, code: u16| -> i32 {
                evs.iter()
                    .find(|e| e.type_ == ty && e.code == code)
                    .map(|e| e.value)
                    .expect("event present")
            };

            assert_eq!(find(EV_KEY, BTN_A), 1);
            assert_eq!(find(EV_KEY, BTN_B), 0);
            assert_eq!(find(EV_KEY, BTN_X), 0);
            assert_eq!(find(EV_KEY, BTN_Y), 1);
            assert_eq!(find(EV_KEY, BTN_MODE), 1);

            assert_eq!(find(EV_ABS, ABS_X), -32768);
            assert_eq!(find(EV_ABS, ABS_Y), 32767);
            assert_eq!(find(EV_ABS, ABS_RX), 1234);
            assert_eq!(find(EV_ABS, ABS_RY), -5678);
            assert_eq!(find(EV_ABS, ABS_Z), 128); // 16384/32767 * 255
            assert_eq!(find(EV_ABS, ABS_RZ), 255); // BIT_RT digital override
            assert_eq!(find(EV_ABS, ABS_HAT0X), 1); // right
            assert_eq!(find(EV_ABS, ABS_HAT0Y), -1); // up
        }

        // Identical submit should emit nothing.
        core.submit(buttons, axes).unwrap();
        assert_eq!(state.borrow().writes.len(), 1);

        // Opposing D-pad inputs cancel to 0; negative trigger clamps to 0.
        core.submit(
            BIT_LEFT | BIT_RIGHT | BIT_UP | BIT_DOWN,
            [0, 0, 0, 0, -500, 32767],
        )
        .unwrap();
        let st = state.borrow();
        assert_eq!(st.writes.len(), 2);
        let evs = &st.writes[1];
        let find = |ty: u16, code: u16| -> Option<i32> {
            evs.iter()
                .find(|e| e.type_ == ty && e.code == code)
                .map(|e| e.value)
        };
        assert_eq!(find(EV_ABS, ABS_HAT0X), Some(0));
        assert_eq!(find(EV_ABS, ABS_HAT0Y), Some(0));
        assert_eq!(find(EV_ABS, ABS_Z), Some(0));
        assert_eq!(find(EV_ABS, ABS_RZ), None); // unchanged at 255
    }

    #[test]
    fn delayed_rumble_repeats_separate_motors_and_survives_late_polls() {
        let (backend, state) = MockBackend::new();
        let mut core = OutputCore::init(0, backend).unwrap();
        let start = Instant::now();
        let mut at = |ms| core.feedback_at(start + Duration::from_millis(ms));
        let upload = |request: u32, id, strong, weak, length, delay| {
            let mut effect = make_rumble_effect(id, strong, weak, length);
            effect.replay.delay = delay;
            let mut st = state.borrow_mut();
            st.pending_uploads.insert(request, effect);
            st.incoming
                .push_back(InputEvent::new(EV_UINPUT, UI_FF_UPLOAD, request as i32));
        };
        let play = |id, count| {
            state
                .borrow_mut()
                .incoming
                .push_back(InputEvent::new(EV_FF, id, count))
        };
        // Two motors share one report. The left should pulse only during
        // [10,30), [40,60), [70,90). The right starts once and stays on.
        upload(1, 0, 500, 0, 20, 10);
        upload(2, 15, 0, 700, 0, 5);
        play(0, 3);
        play(15, 1);
        assert_eq!(at(0), None);
        assert_eq!(at(5), Some((0, 700)));
        assert_eq!(at(9), None);
        assert_eq!(at(10), Some((500, 700)));
        assert_eq!(at(29), None);
        assert_eq!(at(30), Some((0, 700)));
        assert_eq!(at(39), None);
        assert_eq!(at(40), Some((500, 700)));
        assert_eq!(at(60), Some((0, 700)));
        assert_eq!(at(70), Some((500, 700)));
        assert_eq!(at(90), Some((0, 700)));
        play(15, 0);
        play(0, 1);
        assert_eq!(at(100), Some((0, 0)));
        play(0, 0);
        assert_eq!(at(109), None);
        assert_eq!(at(110), None);

        // A stall skips whole cycles in constant time. Replacing an
        // effect resets the delay for just the remaining repetitions.
        play(0, 8);
        assert_eq!(at(200), None);
        assert_eq!(at(395), Some((500, 0)));
        upload(3, 0, 800, 0, 15, 5);
        assert_eq!(at(400), Some((0, 0)));
        assert_eq!(at(405), Some((800, 0)));
        assert_eq!(at(420), Some((0, 0)));
        assert_eq!(at(425), Some((800, 0)));
        assert_eq!(at(440), Some((0, 0)));
        assert_eq!(at(445), None);
        play(0, i32::MAX);
        assert_eq!(at(500), None);
        assert_eq!(at(505), Some((800, 0)));
        assert_eq!(at(50_000_000_000), Some((0, 0)));
        assert_eq!(state.borrow().ended_uploads, vec![(1, 0), (2, 0), (3, 0)]);
    }

    #[test]
    fn late_upload_cannot_restart_expired_rumble() {
        let (backend, state) = MockBackend::new();
        let mut core = OutputCore::init(0, backend).unwrap();
        let start = Instant::now();
        for n in 1..=2 {
            let mut st = state.borrow_mut();
            st.pending_uploads
                .insert(n, make_rumble_effect(3, 100, 10, 25));
            st.incoming
                .push_back(InputEvent::new(EV_UINPUT, UI_FF_UPLOAD, n as i32));
            if n == 1 {
                st.incoming.push_back(InputEvent::new(EV_FF, 3, 1));
            }
            drop(st);
            if n == 1 {
                assert_eq!(core.feedback_at(start), Some((100, 10)));
            } else {
                assert_eq!(
                    core.feedback_at(start + Duration::from_millis(26)),
                    Some((0, 0))
                );
            }
        }
    }

    #[test]
    fn rumble_rejects_invalid_ids_without_aliasing_any_effect() {
        let (backend, state) = MockBackend::new();
        let mut core = OutputCore::init(0, backend).unwrap();
        {
            let mut st = state.borrow_mut();
            for (k, id) in [-1, FF_EFFECTS_MAX as i16, i16::MAX]
                .into_iter()
                .enumerate()
            {
                st.pending_uploads
                    .insert(k as u32, make_rumble_effect(id, 700, 500, 100));
                st.incoming
                    .push_back(InputEvent::new(EV_UINPUT, UI_FF_UPLOAD, k as i32));
                st.incoming.push_back(InputEvent::new(EV_FF, id as u16, 1));
            }
            st.pending_erases.insert(4, 1 << 16);
            st.incoming
                .push_back(InputEvent::new(EV_UINPUT, UI_FF_ERASE, 4));
        }
        assert_eq!(core.feedback_at(Instant::now()), None);
        let st = state.borrow();
        assert_eq!(
            st.ended_uploads,
            vec![(0, -libc::EINVAL), (1, -libc::EINVAL), (2, -libc::EINVAL)]
        );
        assert_eq!(st.ended_erases, vec![(4, -libc::EINVAL)]);
    }

    #[test]
    fn nonblocking_rumble_upload_play_update_gain_expire_erase() {
        let (backend, state) = MockBackend::new();
        let mut core = OutputCore::init(0, backend).unwrap();
        let t0 = Instant::now();

        // Empty queue -> None.
        assert_eq!(core.feedback_at(t0), None);

        // Upload rumble effect id=1 (strong=40000, weak=20000, length=500ms).
        {
            let mut st = state.borrow_mut();
            st.pending_uploads
                .insert(10, make_rumble_effect(1, 40_000, 20_000, 500));
            st.incoming
                .push_back(InputEvent::new(EV_UINPUT, UI_FF_UPLOAD, 10));
        }
        // Upload alone does not start playback.
        assert_eq!(core.feedback_at(t0), None);
        assert_eq!(state.borrow().ended_uploads, vec![(10, 0)]);

        // Play effect id=1 once.
        state
            .borrow_mut()
            .incoming
            .push_back(InputEvent::new(EV_FF, 1, 1));
        assert_eq!(core.feedback_at(t0), Some((40_000, 20_000)));
        // No change on subsequent poll.
        assert_eq!(core.feedback_at(t0 + Duration::from_millis(100)), None);

        // Update playing effect id=1 in-place -> immediately emits new magnitudes.
        {
            let mut st = state.borrow_mut();
            st.pending_uploads
                .insert(11, make_rumble_effect(1, 50_000, 10_000, 500));
            st.incoming
                .push_back(InputEvent::new(EV_UINPUT, UI_FF_UPLOAD, 11));
        }
        let t1 = t0 + Duration::from_millis(200);
        assert_eq!(core.feedback_at(t1), Some((50_000, 10_000)));

        // Half gain scales both motors.
        state
            .borrow_mut()
            .incoming
            .push_back(InputEvent::new(EV_FF, FF_GAIN, 0x8000));
        assert_eq!(core.feedback_at(t1), Some((25_000, 5_000)));

        // Restore full gain, then let effect expire after 500ms from t1.
        state
            .borrow_mut()
            .incoming
            .push_back(InputEvent::new(EV_FF, FF_GAIN, 0xffff));
        assert_eq!(core.feedback_at(t1), Some((50_000, 10_000)));
        assert_eq!(
            core.feedback_at(t1 + Duration::from_millis(500)),
            Some((0, 0))
        );

        // Play again and then erase while playing -> stops rumble cleanly.
        {
            let mut st = state.borrow_mut();
            st.incoming.push_back(InputEvent::new(EV_FF, 1, 1));
        }
        let t2 = t1 + Duration::from_millis(600);
        assert_eq!(core.feedback_at(t2), Some((50_000, 10_000)));

        {
            let mut st = state.borrow_mut();
            st.pending_erases.insert(20, 1);
            st.incoming
                .push_back(InputEvent::new(EV_UINPUT, UI_FF_ERASE, 20));
        }
        assert_eq!(core.feedback_at(t2), Some((0, 0)));
        assert_eq!(state.borrow().ended_erases, vec![(20, 0)]);

        // Unsupported effect type returns -ENOSYS.
        {
            let mut st = state.borrow_mut();
            let mut periodic: FfEffect = unsafe { zeroed() };
            periodic.type_ = 0x51; // FF_PERIODIC
            periodic.id = 2;
            st.pending_uploads.insert(12, periodic);
            st.incoming
                .push_back(InputEvent::new(EV_UINPUT, UI_FF_UPLOAD, 12));
        }
        assert_eq!(core.feedback_at(t2), None);
        assert_eq!(
            state.borrow().ended_uploads.last(),
            Some(&(12, -libc::ENOSYS))
        );
    }
}

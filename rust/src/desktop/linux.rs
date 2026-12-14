use std::io;
use std::mem::size_of;
use std::time::{Duration, Instant};

use super::{DesktopState, MOUSE_HELD_MASK, MOUSE_WHEEL_MASK, VK_TO_EVDEV, wheel_delta_from_edge};

// Linux input / uinput constants (from <linux/input.h>, <linux/input-event-codes.h>, <linux/uinput.h>).
const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_REL: u16 = 0x02;

const SYN_REPORT: u16 = 0x00;

const REL_X: u16 = 0x00;
const REL_Y: u16 = 0x01;
const REL_WHEEL: u16 = 0x08;

const BUS_USB: u16 = 0x03;

const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_SIDE: u16 = 0x113;
const BTN_EXTRA: u16 = 0x114;

const MOUSE_EVDEV_BUTTONS: [u16; 5] = [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE, BTN_SIDE, BTN_EXTRA];

const UINPUT_MAX_NAME_SIZE: usize = 80;

// Virtual desktop device identity (matches linux/src/uinput_desktop.cpp).
const DESKTOP_VENDOR: u16 = 0x1209;
const DESKTOP_PRODUCT: u16 = 0x5052;
const DESKTOP_VERSION: u16 = 0x0100;
const DESKTOP_NAME: &[u8] = b"PadRelay Desktop";

// Linux asm-generic ioctl encoding (x86/x86_64/ARM/AArch64/RISC-V).
const IOC_NONE: u32 = 0;
const IOC_WRITE: u32 = 1;

const fn ioc(dir: u32, ty: u8, nr: u8, size: usize) -> libc::Ioctl {
    (((dir) << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | (nr as u32)) as libc::Ioctl
}

const fn io_cmd(ty: u8, nr: u8) -> libc::Ioctl {
    ioc(IOC_NONE, ty, nr, 0)
}

const fn iow_cmd<T>(ty: u8, nr: u8) -> libc::Ioctl {
    ioc(IOC_WRITE, ty, nr, size_of::<T>())
}

const UI_DEV_CREATE: libc::Ioctl = io_cmd(b'U', 1);
const UI_DEV_DESTROY: libc::Ioctl = io_cmd(b'U', 2);
const UI_DEV_SETUP: libc::Ioctl = iow_cmd::<UinputSetup>(b'U', 3);
const UI_SET_EVBIT: libc::Ioctl = iow_cmd::<libc::c_int>(b'U', 100);
const UI_SET_KEYBIT: libc::Ioctl = iow_cmd::<libc::c_int>(b'U', 101);
const UI_SET_RELBIT: libc::Ioctl = iow_cmd::<libc::c_int>(b'U', 102);

/// Maximum events emitted in a single `submit` call:
/// at most 124 unique evdev keys + 5 mouse buttons + 3 rel axes + 1 SYN_REPORT = 133.
const MAX_BATCH: usize = 144;
const MAX_EINTR_RETRIES: usize = 16;
const OPEN_RETRY_COOLDOWN: Duration = Duration::from_secs(3);

/// 256-bit bitmap of all unique keyboard evdev `KEY_*` codes advertised to uinput.
const ADVERTISED_EVDEV_KEYS: [u64; 4] = build_advertised_evdev_keys();

/// 256-bit bitmap of keyboard modifier evdev `KEY_*` codes.
const MODIFIER_EVDEV_MASK: [u64; 4] = build_modifier_evdev_mask();

const fn build_advertised_evdev_keys() -> [u64; 4] {
    let mut mask = [0u64; 4];
    let mut vk = 1usize;
    while vk < 256 {
        let code = VK_TO_EVDEV[vk] as usize;
        if code != 0 && code < 256 {
            mask[code / 64] |= 1u64 << (code % 64);
        }
        vk += 1;
    }
    mask
}

const fn build_modifier_evdev_mask() -> [u64; 4] {
    let mut mask = [0u64; 4];
    let modifiers = [
        42usize, // KEY_LEFTSHIFT
        54,      // KEY_RIGHTSHIFT
        29,      // KEY_LEFTCTRL
        97,      // KEY_RIGHTCTRL
        56,      // KEY_LEFTALT
        100,     // KEY_RIGHTALT
        125,     // KEY_LEFTMETA
        126,     // KEY_RIGHTMETA
    ];
    let mut i = 0;
    while i < modifiers.len() {
        let code = modifiers[i];
        mask[code / 64] |= 1u64 << (code % 64);
        i += 1;
    }
    mask
}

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
    const fn new(type_: u16, code: u16, value: i32) -> Self {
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
#[derive(Copy, Clone)]
struct UinputSetup {
    id: InputId,
    name: [libc::c_char; UINPUT_MAX_NAME_SIZE],
    ff_effects_max: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteError {
    WouldBlock,
    Interrupted,
    WriteZero,
    Fatal(i32),
    Other(i32),
}

fn is_fatal_errno(code: i32) -> bool {
    matches!(
        code,
        libc::EIO | libc::ENODEV | libc::EBADF | libc::EPIPE | libc::ENXIO
    )
}

fn format_io_error(prefix: &str, err: &io::Error) -> String {
    match err.raw_os_error() {
        Some(code) => format!("{prefix} (errno {code})"),
        None => prefix.to_string(),
    }
}

trait LinuxDevice {
    fn is_open(&self) -> bool;
    fn open(&mut self) -> io::Result<()>;
    fn set_bit(&mut self, req: libc::Ioctl, bit: u16) -> io::Result<()>;
    fn dev_setup(&mut self, setup: &UinputSetup) -> io::Result<()>;
    fn dev_create(&mut self) -> io::Result<()>;
    fn dev_destroy(&mut self) -> io::Result<()>;
    fn write_events(&mut self, events: &[InputEvent]) -> Result<(), WriteError>;
    fn close(&mut self);
}

struct UinputDevice {
    fd: libc::c_int,
    created: bool,
}

impl UinputDevice {
    const fn new() -> Self {
        Self {
            fd: -1,
            created: false,
        }
    }

    #[cfg(test)]
    fn from_test_fd(fd: libc::c_int) -> Self {
        Self { fd, created: false }
    }

    fn ioctl_unit(&self, req: libc::Ioctl) -> io::Result<()> {
        for _ in 0..MAX_EINTR_RETRIES {
            let rc = unsafe { libc::ioctl(self.fd, req) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
        Err(io::Error::from_raw_os_error(libc::EINTR))
    }

    fn ioctl_int(&self, req: libc::Ioctl, val: libc::c_int) -> io::Result<()> {
        for _ in 0..MAX_EINTR_RETRIES {
            let rc = unsafe { libc::ioctl(self.fd, req, val) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
        Err(io::Error::from_raw_os_error(libc::EINTR))
    }

    fn ioctl_ptr<T>(&self, req: libc::Ioctl, ptr: *const T) -> io::Result<()> {
        for _ in 0..MAX_EINTR_RETRIES {
            let rc = unsafe { libc::ioctl(self.fd, req, ptr) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
        Err(io::Error::from_raw_os_error(libc::EINTR))
    }
}

impl LinuxDevice for UinputDevice {
    fn is_open(&self) -> bool {
        self.fd >= 0
    }

    fn open(&mut self) -> io::Result<()> {
        const PATHS: [&[u8]; 2] = [b"/dev/uinput\0", b"/dev/input/uinput\0"];
        let mut last_err = None;
        for path in PATHS {
            let mut fd = unsafe {
                libc::open(
                    path.as_ptr().cast::<libc::c_char>(),
                    libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                fd = unsafe {
                    libc::open(
                        path.as_ptr().cast::<libc::c_char>(),
                        libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
                    )
                };
            }
            if fd >= 0 {
                self.fd = fd;
                self.created = false;
                return Ok(());
            }
            let err = io::Error::last_os_error();
            let raw = err.raw_os_error();
            last_err = Some(err);
            if raw != Some(libc::ENOENT) {
                break;
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::from_raw_os_error(libc::ENOENT)))
    }

    fn set_bit(&mut self, req: libc::Ioctl, bit: u16) -> io::Result<()> {
        self.ioctl_int(req, libc::c_int::from(bit))
    }

    fn dev_setup(&mut self, setup: &UinputSetup) -> io::Result<()> {
        self.ioctl_ptr(UI_DEV_SETUP, setup)
    }

    fn dev_create(&mut self) -> io::Result<()> {
        self.ioctl_unit(UI_DEV_CREATE)?;
        self.created = true;
        Ok(())
    }

    fn dev_destroy(&mut self) -> io::Result<()> {
        if self.fd < 0 || !self.created {
            return Ok(());
        }
        self.created = false;
        self.ioctl_unit(UI_DEV_DESTROY)
    }

    fn write_events(&mut self, events: &[InputEvent]) -> Result<(), WriteError> {
        if events.is_empty() {
            return Ok(());
        }
        let total = std::mem::size_of_val(events);
        let bytes = events.as_ptr().cast::<u8>();
        let mut written = 0usize;
        let mut eintr_count = 0usize;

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
                return Err(WriteError::WriteZero);
            }
            let err = io::Error::last_os_error();
            let code = err.raw_os_error().unwrap_or(0);
            if code == libc::EINTR {
                eintr_count += 1;
                if eintr_count >= MAX_EINTR_RETRIES {
                    return if written == 0 {
                        Err(WriteError::Interrupted)
                    } else {
                        Err(WriteError::Fatal(code))
                    };
                }
                continue;
            }
            if written == 0 && (code == libc::EAGAIN || code == libc::EWOULDBLOCK) {
                return Err(WriteError::WouldBlock);
            }
            if is_fatal_errno(code) || written > 0 {
                return Err(WriteError::Fatal(code));
            }
            return Err(WriteError::Other(code));
        }
        Ok(())
    }

    fn close(&mut self) {
        if self.fd >= 0 {
            let fd = self.fd;
            self.fd = -1;
            self.created = false;
            let _ = unsafe { libc::close(fd) };
        }
    }
}

fn map_vks_to_evdev(keys: [u64; 4]) -> [u64; 4] {
    let mut evdev = [0u64; 4];
    for (word_idx, &word_val) in keys.iter().enumerate() {
        let mut word = word_val;
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let vk = word_idx * 64 + bit;
            let code = VK_TO_EVDEV[vk] as usize;
            if code != 0 && code < 256 {
                evdev[code / 64] |= 1u64 << (code % 64);
            }
            word &= word - 1;
        }
    }
    evdev
}

struct EventBatch {
    events: [InputEvent; MAX_BATCH],
    len: usize,
}

impl EventBatch {
    const fn new() -> Self {
        Self {
            events: [InputEvent::new(0, 0, 0); MAX_BATCH],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, type_: u16, code: u16, value: i32) {
        if self.len < MAX_BATCH {
            self.events[self.len] = InputEvent::new(type_, code, value);
            self.len += 1;
        }
    }

    fn push_key_diffs(&mut self, from: [u64; 4], to: [u64; 4], down: bool, modifiers: bool) {
        let val = i32::from(down);
        for word_idx in 0..4 {
            let mut diff = if down {
                to[word_idx] & !from[word_idx]
            } else {
                from[word_idx] & !to[word_idx]
            };
            let mod_mask = MODIFIER_EVDEV_MASK[word_idx];
            if modifiers {
                diff &= mod_mask;
            } else {
                diff &= !mod_mask;
            }
            while diff != 0 {
                let bit = diff.trailing_zeros() as usize;
                let code = (word_idx * 64 + bit) as u16;
                self.push(EV_KEY, code, val);
                diff &= diff - 1;
            }
        }
    }

    fn push_mouse_diffs(&mut self, from: u8, to: u8, down: bool) {
        let val = i32::from(down);
        let mut diff = if down { to & !from } else { from & !to } & MOUSE_HELD_MASK;
        while diff != 0 {
            let bit = diff.trailing_zeros() as usize;
            if let Some(&code) = MOUSE_EVDEV_BUTTONS.get(bit) {
                self.push(EV_KEY, code, val);
            }
            diff &= diff - 1;
        }
    }
}

struct LinuxDesktopCore<D: LinuxDevice> {
    dev: D,
    held_keys: [u64; 4],
    held_mouse: u8,
    last_wheel: u8,
    open_retry_after: Option<Instant>,
    last_open_error: Option<String>,
}

impl<D: LinuxDevice> LinuxDesktopCore<D> {
    const fn with_device(dev: D) -> Self {
        Self {
            dev,
            held_keys: [0; 4],
            held_mouse: 0,
            last_wheel: 0,
            open_retry_after: None,
            last_open_error: None,
        }
    }

    #[inline]
    fn has_held(&self) -> bool {
        (self.held_keys[0] | self.held_keys[1] | self.held_keys[2] | self.held_keys[3]) != 0
            || (self.held_mouse & MOUSE_HELD_MASK) != 0
    }

    fn configure_device(&mut self) -> Result<(), String> {
        self.dev
            .open()
            .map_err(|e| format_io_error("desktop uinput open failed", &e))?;

        let setup_res = (|| -> Result<(), String> {
            for (ev, name) in [(EV_KEY, "EV_KEY"), (EV_REL, "EV_REL"), (EV_SYN, "EV_SYN")] {
                self.dev.set_bit(UI_SET_EVBIT, ev).map_err(|e| {
                    format_io_error(&format!("desktop uinput setup failed: {name}"), &e)
                })?;
            }

            for (word_idx, &word_val) in ADVERTISED_EVDEV_KEYS.iter().enumerate() {
                let mut word = word_val;
                while word != 0 {
                    let bit = word.trailing_zeros() as usize;
                    let code = (word_idx * 64 + bit) as u16;
                    self.dev.set_bit(UI_SET_KEYBIT, code).map_err(|e| {
                        format_io_error("desktop uinput setup failed: UI_SET_KEYBIT", &e)
                    })?;
                    word &= word - 1;
                }
            }
            for &btn in &MOUSE_EVDEV_BUTTONS {
                self.dev.set_bit(UI_SET_KEYBIT, btn).map_err(|e| {
                    format_io_error("desktop uinput setup failed: UI_SET_KEYBIT", &e)
                })?;
            }

            for (rel, name) in [(REL_X, "REL_X"), (REL_Y, "REL_Y"), (REL_WHEEL, "REL_WHEEL")] {
                self.dev.set_bit(UI_SET_RELBIT, rel).map_err(|e| {
                    format_io_error(&format!("desktop uinput setup failed: {name}"), &e)
                })?;
            }

            let mut name = [0 as libc::c_char; UINPUT_MAX_NAME_SIZE];
            for (dst, &src) in name.iter_mut().zip(DESKTOP_NAME.iter()) {
                *dst = src as libc::c_char;
            }
            let setup = UinputSetup {
                id: InputId {
                    bustype: BUS_USB,
                    vendor: DESKTOP_VENDOR,
                    product: DESKTOP_PRODUCT,
                    version: DESKTOP_VERSION,
                },
                name,
                ff_effects_max: 0,
            };
            self.dev
                .dev_setup(&setup)
                .map_err(|e| format_io_error("desktop uinput setup failed: UI_DEV_SETUP", &e))?;
            self.dev
                .dev_create()
                .map_err(|e| format_io_error("desktop uinput setup failed: UI_DEV_CREATE", &e))?;
            Ok(())
        })();

        if let Err(err) = setup_res {
            self.dev.close();
            return Err(err);
        }

        self.held_keys = [0; 4];
        self.held_mouse = 0;
        self.open_retry_after = None;
        self.last_open_error = None;
        Ok(())
    }

    fn ensure_open(&mut self, now: Instant) -> Result<(), String> {
        if self.dev.is_open() {
            return Ok(());
        }
        if let Some(until) = self.open_retry_after
            && now < until
        {
            return Err(self
                .last_open_error
                .clone()
                .unwrap_or_else(|| "desktop uinput open failed".to_string()));
        }
        match self.configure_device() {
            Ok(()) => Ok(()),
            Err(err) => {
                self.open_retry_after = Some(now + OPEN_RETRY_COOLDOWN);
                self.last_open_error = Some(err.clone());
                Err(err)
            }
        }
    }

    fn teardown_after_fatal(&mut self, now: Instant) {
        let _ = self.dev.dev_destroy();
        self.dev.close();
        self.held_keys = [0; 4];
        self.held_mouse = 0;
        self.last_wheel = 0;
        self.open_retry_after = Some(now + OPEN_RETRY_COOLDOWN);
    }

    fn submit_at(
        &mut self,
        state: DesktopState,
        dx: i32,
        dy: i32,
        now: Instant,
    ) -> Result<(), String> {
        let next_keys = map_vks_to_evdev(state.keys);
        let next_mouse = state.mouse & MOUSE_HELD_MASK;
        let wheel = wheel_delta_from_edge(self.last_wheel, state.mouse);

        let mut batch = EventBatch::new();

        // 1. Release old outputs: non-modifier keys -> modifier keys -> mouse buttons
        batch.push_key_diffs(self.held_keys, next_keys, false, false);
        batch.push_key_diffs(self.held_keys, next_keys, false, true);
        batch.push_mouse_diffs(self.held_mouse, next_mouse, false);

        // 2. Press new outputs: modifier keys -> non-modifier keys -> mouse buttons
        batch.push_key_diffs(self.held_keys, next_keys, true, true);
        batch.push_key_diffs(self.held_keys, next_keys, true, false);
        batch.push_mouse_diffs(self.held_mouse, next_mouse, true);

        // 3. Relative motion and rising-edge scroll wheel
        if dx != 0 {
            batch.push(EV_REL, REL_X, dx);
        }
        if dy != 0 {
            batch.push(EV_REL, REL_Y, dy);
        }
        if wheel != 0 {
            batch.push(EV_REL, REL_WHEEL, wheel);
        }

        if batch.len == 0 {
            self.last_wheel = state.mouse & MOUSE_WHEEL_MASK;
            return Ok(());
        }

        self.ensure_open(now)?;

        batch.push(EV_SYN, SYN_REPORT, 0);

        match self.dev.write_events(&batch.events[..batch.len]) {
            Ok(()) => {
                self.held_keys = next_keys;
                self.held_mouse = next_mouse;
                self.last_wheel = state.mouse & MOUSE_WHEEL_MASK;
                Ok(())
            }
            Err(WriteError::WouldBlock) => Err("desktop uinput write would block".to_string()),
            Err(WriteError::Interrupted) => Err("desktop uinput write interrupted".to_string()),
            Err(WriteError::Other(code)) => {
                Err(format!("desktop uinput write failed (errno {code})"))
            }
            Err(WriteError::WriteZero) => {
                self.teardown_after_fatal(now);
                Err("desktop uinput write returned zero".to_string())
            }
            Err(WriteError::Fatal(code)) => {
                self.teardown_after_fatal(now);
                Err(format!("desktop uinput write failed (errno {code})"))
            }
        }
    }

    fn release_at(&mut self, now: Instant) -> Result<(), String> {
        self.last_wheel = 0;
        if !self.dev.is_open() {
            self.held_keys = [0; 4];
            self.held_mouse = 0;
            return Ok(());
        }
        if !self.has_held() {
            return Ok(());
        }

        let mut batch = EventBatch::new();
        batch.push_key_diffs(self.held_keys, [0; 4], false, false);
        batch.push_key_diffs(self.held_keys, [0; 4], false, true);
        batch.push_mouse_diffs(self.held_mouse, 0, false);
        batch.push(EV_SYN, SYN_REPORT, 0);

        match self.dev.write_events(&batch.events[..batch.len]) {
            Ok(()) => {
                self.held_keys = [0; 4];
                self.held_mouse = 0;
                Ok(())
            }
            Err(WriteError::WouldBlock) => Err("desktop uinput write would block".to_string()),
            Err(WriteError::Interrupted) => Err("desktop uinput write interrupted".to_string()),
            Err(WriteError::Other(code)) => {
                Err(format!("desktop uinput write failed (errno {code})"))
            }
            Err(WriteError::WriteZero) => {
                self.teardown_after_fatal(now);
                Err("desktop uinput write returned zero".to_string())
            }
            Err(WriteError::Fatal(code)) => {
                self.teardown_after_fatal(now);
                Err(format!("desktop uinput write failed (errno {code})"))
            }
        }
    }
}

impl<D: LinuxDevice> Drop for LinuxDesktopCore<D> {
    fn drop(&mut self) {
        if self.dev.is_open() {
            if self.has_held() {
                let _ = self.release_at(Instant::now());
            }
            let _ = self.dev.dev_destroy();
            self.dev.close();
        }
    }
}

pub(crate) struct LinuxDesktop {
    core: LinuxDesktopCore<UinputDevice>,
}

impl LinuxDesktop {
    pub(crate) const fn new() -> Self {
        Self {
            core: LinuxDesktopCore::with_device(UinputDevice::new()),
        }
    }

    pub(crate) fn submit(&mut self, state: DesktopState, dx: i32, dy: i32) -> Result<(), String> {
        self.core.submit_at(state, dx, dy, Instant::now())
    }

    pub(crate) fn release(&mut self) -> Result<(), String> {
        self.core.release_at(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{MOUSE_WHEEL_DOWN, MOUSE_WHEEL_UP};

    struct MockLinuxDevice {
        open: bool,
        open_calls: usize,
        open_fail_errno: Option<i32>,
        evbits: Vec<u16>,
        keybits: Vec<u16>,
        relbits: Vec<u16>,
        setup_name: Option<String>,
        setup_id: Option<InputId>,
        created: bool,
        destroyed: usize,
        closed: usize,
        written: Vec<InputEvent>,
        next_write_err: Option<WriteError>,
    }

    impl MockLinuxDevice {
        fn new() -> Self {
            Self {
                open: false,
                open_calls: 0,
                open_fail_errno: None,
                evbits: Vec::new(),
                keybits: Vec::new(),
                relbits: Vec::new(),
                setup_name: None,
                setup_id: None,
                created: false,
                destroyed: 0,
                closed: 0,
                written: Vec::new(),
                next_write_err: None,
            }
        }
    }

    impl LinuxDevice for MockLinuxDevice {
        fn is_open(&self) -> bool {
            self.open
        }

        fn open(&mut self) -> io::Result<()> {
            self.open_calls += 1;
            if let Some(code) = self.open_fail_errno {
                return Err(io::Error::from_raw_os_error(code));
            }
            self.open = true;
            Ok(())
        }

        fn set_bit(&mut self, req: libc::Ioctl, bit: u16) -> io::Result<()> {
            if req == UI_SET_EVBIT {
                self.evbits.push(bit);
            } else if req == UI_SET_KEYBIT {
                self.keybits.push(bit);
            } else if req == UI_SET_RELBIT {
                self.relbits.push(bit);
            }
            Ok(())
        }

        fn dev_setup(&mut self, setup: &UinputSetup) -> io::Result<()> {
            self.setup_id = Some(setup.id);
            let bytes: Vec<u8> = setup
                .name
                .iter()
                .take_while(|&&c| c != 0)
                .map(|&c| c as u8)
                .collect();
            self.setup_name = Some(String::from_utf8(bytes).unwrap());
            Ok(())
        }

        fn dev_create(&mut self) -> io::Result<()> {
            self.created = true;
            Ok(())
        }

        fn dev_destroy(&mut self) -> io::Result<()> {
            if self.created {
                self.destroyed += 1;
                self.created = false;
            }
            Ok(())
        }

        fn write_events(&mut self, events: &[InputEvent]) -> Result<(), WriteError> {
            if let Some(err) = self.next_write_err.take() {
                return Err(err);
            }
            self.written.extend_from_slice(events);
            Ok(())
        }

        fn close(&mut self) {
            if self.open {
                self.open = false;
                self.closed += 1;
            }
        }
    }

    fn state_with_vks(vks: &[u8], mouse: u8) -> DesktopState {
        let mut s = DesktopState {
            keys: [0; 4],
            mouse,
        };
        for &vk in vks {
            s.keys[vk as usize / 64] |= 1u64 << (vk % 64);
        }
        s
    }

    #[test]
    fn lazy_open_does_not_open_when_unused() {
        let now = Instant::now();
        let mut dev = LinuxDesktopCore::with_device(MockLinuxDevice::new());
        dev.submit_at(DesktopState::default(), 0, 0, now).unwrap();
        // Unmapped VK 0 and unused mouse bit 7 stay idle.
        dev.submit_at(
            DesktopState {
                keys: [1, 0, 0, 0],
                mouse: 0x80,
            },
            0,
            0,
            now,
        )
        .unwrap();
        dev.release_at(now).unwrap();
        assert_eq!(dev.dev.open_calls, 0);
        assert!(!dev.dev.is_open());
    }

    #[test]
    fn setup_advertises_expected_capabilities_and_identity() {
        let now = Instant::now();
        let mut dev = LinuxDesktopCore::with_device(MockLinuxDevice::new());
        dev.submit_at(state_with_vks(b"A", 0), 0, 0, now).unwrap();

        assert_eq!(dev.dev.open_calls, 1);
        assert!(dev.dev.created);
        assert_eq!(dev.dev.evbits, vec![EV_KEY, EV_REL, EV_SYN]);
        assert_eq!(dev.dev.relbits, vec![REL_X, REL_Y, REL_WHEEL]);
        assert_eq!(dev.dev.setup_name.as_deref(), Some("PadRelay Desktop"));
        assert_eq!(
            dev.dev.setup_id,
            Some(InputId {
                bustype: BUS_USB,
                vendor: DESKTOP_VENDOR,
                product: DESKTOP_PRODUCT,
                version: DESKTOP_VERSION,
            })
        );
        // Contains mouse buttons and mapped keys without duplicates.
        for btn in MOUSE_EVDEV_BUTTONS {
            assert!(dev.dev.keybits.contains(&btn));
        }
        assert!(dev.dev.keybits.contains(&30)); // KEY_A
        assert!(dev.dev.keybits.contains(&194)); // KEY_F24
        assert!(!dev.dev.keybits.contains(&0));
    }

    #[test]
    fn modifier_ordering_mouse_motion_and_wheel_edges() {
        let now = Instant::now();
        let mut dev = LinuxDesktopCore::with_device(MockLinuxDevice::new());

        // Press Left Ctrl (0xA2 -> 29) + C (67 -> 46) + Left mouse + motion + wheel up
        let s1 = state_with_vks(&[b'C', 0xA2], 0x01 | MOUSE_WHEEL_UP);
        dev.submit_at(s1, 10, -4, now).unwrap();
        assert_eq!(
            dev.dev.written,
            vec![
                InputEvent::new(EV_KEY, 29, 1), // KEY_LEFTCTRL down first
                InputEvent::new(EV_KEY, 46, 1), // KEY_C down second
                InputEvent::new(EV_KEY, BTN_LEFT, 1),
                InputEvent::new(EV_REL, REL_X, 10),
                InputEvent::new(EV_REL, REL_Y, -4),
                InputEvent::new(EV_REL, REL_WHEEL, 1),
                InputEvent::new(EV_SYN, SYN_REPORT, 0),
            ]
        );
        dev.dev.written.clear();

        // Holding wheel up emits nothing
        dev.submit_at(s1, 0, 0, now).unwrap();
        assert!(dev.dev.written.is_empty());

        // Switch to Right Shift (0xA1 -> 54) + V (86 -> 47), release old combo, trigger wheel down
        let s2 = state_with_vks(&[0xA1, b'V'], MOUSE_WHEEL_DOWN);
        dev.submit_at(s2, 0, 0, now).unwrap();
        assert_eq!(
            dev.dev.written,
            vec![
                InputEvent::new(EV_KEY, 46, 0),       // KEY_C up first
                InputEvent::new(EV_KEY, 29, 0),       // KEY_LEFTCTRL up second
                InputEvent::new(EV_KEY, BTN_LEFT, 0), // mouse up
                InputEvent::new(EV_KEY, 54, 1),       // KEY_RIGHTSHIFT down
                InputEvent::new(EV_KEY, 47, 1),       // KEY_V down
                InputEvent::new(EV_REL, REL_WHEEL, -1),
                InputEvent::new(EV_SYN, SYN_REPORT, 0),
            ]
        );
        dev.dev.written.clear();

        // Explicit release frees non-modifier before modifier
        dev.release_at(now).unwrap();
        assert_eq!(
            dev.dev.written,
            vec![
                InputEvent::new(EV_KEY, 47, 0),
                InputEvent::new(EV_KEY, 54, 0),
                InputEvent::new(EV_SYN, SYN_REPORT, 0),
            ]
        );
    }

    #[test]
    fn would_block_rolls_back_and_retries_next_frame() {
        let now = Instant::now();
        let mut dev = LinuxDesktopCore::with_device(MockLinuxDevice::new());
        dev.submit_at(state_with_vks(b"A", 0), 0, 0, now).unwrap();
        dev.dev.written.clear();

        dev.dev.next_write_err = Some(WriteError::WouldBlock);
        let err = dev
            .submit_at(state_with_vks(b"AB", 0), 0, 0, now)
            .unwrap_err();
        assert_eq!(err, "desktop uinput write would block");
        assert!(dev.dev.is_open());

        // Next submit retries B down because state was rolled back.
        dev.submit_at(state_with_vks(b"AB", 0), 0, 0, now).unwrap();
        assert_eq!(
            dev.dev.written,
            vec![
                InputEvent::new(EV_KEY, 48, 1), // KEY_B
                InputEvent::new(EV_SYN, SYN_REPORT, 0),
            ]
        );
    }

    #[test]
    fn fatal_error_tears_down_and_respects_open_retry_cooldown() {
        let t0 = Instant::now();
        let mut dev = LinuxDesktopCore::with_device(MockLinuxDevice::new());
        dev.submit_at(state_with_vks(b"A", 0), 0, 0, t0).unwrap();

        dev.dev.next_write_err = Some(WriteError::Fatal(libc::ENODEV));
        let err = dev
            .submit_at(state_with_vks(b"B", 0), 0, 0, t0)
            .unwrap_err();
        assert!(err.contains("desktop uinput write failed"));
        assert!(!dev.dev.is_open());
        assert_eq!(dev.dev.destroyed, 1);
        assert_eq!(dev.dev.closed, 1);
        assert!(!dev.has_held());

        // Inside cooldown window: no reopen attempted
        let calls_before = dev.dev.open_calls;
        assert!(
            dev.submit_at(state_with_vks(b"B", 0), 0, 0, t0 + Duration::from_secs(1))
                .is_err()
        );
        assert_eq!(dev.dev.open_calls, calls_before);

        // After cooldown: reopens cleanly and submits B
        dev.submit_at(
            state_with_vks(b"B", 0),
            0,
            0,
            t0 + OPEN_RETRY_COOLDOWN + Duration::from_millis(1),
        )
        .unwrap();
        assert_eq!(dev.dev.open_calls, calls_before + 1);
        assert!(dev.dev.is_open());
    }

    #[test]
    fn open_failure_returns_stable_error_without_private_paths() {
        let now = Instant::now();
        let mut mock = MockLinuxDevice::new();
        mock.open_fail_errno = Some(libc::EACCES);
        let mut dev = LinuxDesktopCore::with_device(mock);

        let err = dev
            .submit_at(state_with_vks(b"A", 0), 0, 0, now)
            .unwrap_err();
        assert_eq!(
            err,
            format!("desktop uinput open failed (errno {})", libc::EACCES)
        );
        assert!(!err.contains("/home"));
        assert!(!err.contains("Users"));
    }

    #[test]
    fn pipe_roundtrip_proves_binary_input_event_encoding_and_drop_release() {
        let mut fds = [-1 as libc::c_int; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let read_fd = fds[0];
        let write_fd = fds[1];

        let now = Instant::now();
        {
            let mut dev = LinuxDesktopCore::with_device(UinputDevice::from_test_fd(write_fd));
            // Press Left Shift (0xA0 -> 42) + A (65 -> 30) + dx=5, dy=-3
            dev.submit_at(state_with_vks(&[0xA0, b'A'], 0x02), 5, -3, now)
                .unwrap();
            // Dropping `dev` must emit release events for A, Left Shift, Right mouse + SYN_REPORT
            // and close `write_fd`.
        }

        let mut raw = Vec::new();
        let mut buf = [0u8; 512];
        loop {
            let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n as usize]);
        }
        unsafe {
            libc::close(read_fd);
        }

        let ev_size = size_of::<InputEvent>();
        assert_eq!(raw.len() % ev_size, 0);
        let count = raw.len() / ev_size;
        let mut events = Vec::with_capacity(count);
        for chunk in raw.chunks_exact(ev_size) {
            let mut ev = InputEvent::new(0, 0, 0);
            unsafe {
                std::ptr::copy_nonoverlapping(
                    chunk.as_ptr(),
                    (&mut ev as *mut InputEvent).cast::<u8>(),
                    ev_size,
                );
            }
            events.push(ev);
        }

        assert_eq!(
            events,
            vec![
                // First submit: modifier -> key -> mouse -> motion -> SYN
                InputEvent::new(EV_KEY, 42, 1),
                InputEvent::new(EV_KEY, 30, 1),
                InputEvent::new(EV_KEY, BTN_RIGHT, 1),
                InputEvent::new(EV_REL, REL_X, 5),
                InputEvent::new(EV_REL, REL_Y, -3),
                InputEvent::new(EV_SYN, SYN_REPORT, 0),
                // Drop release: non-modifier -> modifier -> mouse -> SYN
                InputEvent::new(EV_KEY, 30, 0),
                InputEvent::new(EV_KEY, 42, 0),
                InputEvent::new(EV_KEY, BTN_RIGHT, 0),
                InputEvent::new(EV_SYN, SYN_REPORT, 0),
            ]
        );
    }
}

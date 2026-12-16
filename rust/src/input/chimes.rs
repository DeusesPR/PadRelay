//! On-demand, output-only haptic commands for a connected Triton. The pinned
//! SDL gamepad effect API only sends feature reports. These small reports use
//! the interrupt OUT endpoint, so reuse SDL's HID API on the *same* device
//! path, without enumerating or probing any other controller.
use super::*;
use std::ffi::CString;
use std::ptr::NonNull;

type Handle = *mut c_void;
type Open = unsafe extern "C" fn(*const c_char) -> Handle;
type Info = unsafe extern "C" fn(Handle) -> *const Identity;
type Write = unsafe extern "C" fn(Handle, *const u8, usize) -> c_int;
type Read = unsafe extern "C" fn(Handle, *mut u8, usize, c_int) -> c_int;
type Close = unsafe extern "C" fn(Handle) -> c_int;

// Only the stable prefix of SDL_hid_device_info is accessed.
#[repr(C)]
struct Identity {
    path: *const c_char,
    vendor: u16,
    product: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Idle,
    Script,
    Stream,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Buffer {
    Ready,
    Full,
    Failed,
}

// A stereo packet writes to both motors at once. A request for more data
// on the left must not override a full buffer on the right (or vice versa).
#[derive(Default)]
struct Stream {
    full: u8,
    sent: bool,
}

impl Stream {
    fn feedback(&mut self, channel: u8, flags: u8) -> bool {
        const OVERRUN: u8 = 1;
        const STOPPED: u8 = 2;
        const LOW: u8 = 4;
        const HIGH: u8 = 8;
        const REJECTED: u8 = 0x10 | 0x40;
        if channel > 1 {
            return true;
        }
        if flags & REJECTED != 0 || self.sent && flags & STOPPED != 0 {
            return false;
        }
        if flags & (HIGH | OVERRUN) != 0 {
            self.full |= 1 << channel;
        } else if flags & LOW != 0 {
            self.full &= !(1 << channel);
        }
        true
    }
}

/// Owned by Input and destroyed before the SDL session or library is closed.
enum Transport {
    Sdl {
        handle: NonNull<c_void>,
        write: Write,
        read: Read,
        close: Close,
    },
    #[cfg(target_os = "linux")]
    Reserved(std::fs::File),
}

impl Transport {
    fn send(&mut self, packet: &[u8]) -> bool {
        match self {
            // SAFETY: writes are synchronous. Windows can pad to the
            // interface's maximum report length.
            Self::Sdl { handle, write, .. } => unsafe {
                write(handle.as_ptr(), packet.as_ptr(), packet.len()) >= packet.len() as c_int
            },
            #[cfg(target_os = "linux")]
            Self::Reserved(file) => std::io::Write::write(file, packet).ok() == Some(packet.len()),
        }
    }

    fn read(&mut self, bytes: &mut [u8]) -> c_int {
        match self {
            // SAFETY: the port owns the handle. Reads never wait for input.
            Self::Sdl { handle, read, .. } => unsafe {
                read(handle.as_ptr(), bytes.as_mut_ptr(), bytes.len(), 0)
            },
            #[cfg(target_os = "linux")]
            Self::Reserved(file) => match std::io::Read::read(file, bytes) {
                Ok(n) => n as c_int,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => 0,
                Err(_) => -1,
            },
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        match self {
            // SAFETY: this handle closes once before its library unloads.
            Self::Sdl { handle, close, .. } => unsafe {
                close(handle.as_ptr());
            },
            #[cfg(target_os = "linux")]
            Self::Reserved(_) => {}
        }
    }
}

pub(super) struct Port {
    transport: Transport,
    mode: Mode,
    slot: usize,
    id: u32,
    stream: Stream,
}

/// A worker may open its own HID handle. No SDL gamepad pointer, borrowed
/// path or open HID handle can cross the thread boundary.
pub(super) struct Target {
    #[cfg(target_os = "linux")]
    reserved: Option<std::fs::File>,
    path: CString,
    id: u32,
    slot: usize,
    product: u16,
    open: Open,
    info: Info,
    write: Write,
    read: Read,
    close: Close,
}

impl Target {
    pub(super) fn capture(input: &Input, index: usize, id: u32) -> Option<Self> {
        let slot = input.core.slots.get(index)?.as_ref()?;
        if input.source() != Source::Direct
            || slot.id != id
            || !is_steam_controller(VALVE_VENDOR_ID, slot.info.product)
        {
            return None;
        }
        let backend = &input.core.backend;
        let lib = &backend._lib;
        // SAFETY: declarations match the pinned SDL3/SDL_hidapi.h. The
        // controller handle and NUL-terminated path are borrowed from this
        // SDL session and remain valid until the next mutable input poll.
        unsafe {
            let open: Open = load_symbol(lib, b"SDL_hid_open_path\0").ok()?;
            #[cfg(windows)]
            let open: Open = load_symbol(lib, b"PadRelay_OpenHaptics\0").unwrap_or(open);
            let info: Info = load_symbol(lib, b"SDL_hid_get_device_info\0").ok()?;
            let write: Write = load_symbol(lib, b"SDL_hid_write\0").ok()?;
            let read: Read = load_symbol(lib, b"SDL_hid_read_timeout\0").ok()?;
            let close: Close = load_symbol(lib, b"SDL_hid_close\0").ok()?;
            let path = (backend.fns.get_gamepad_path)(slot.handle);
            if path.is_null()
                || CStr::from_ptr(path).to_bytes().is_empty()
                || !(backend.fns.gamepad_connected)(slot.handle)
            {
                return None;
            }
            Some(Self {
                #[cfg(target_os = "linux")]
                reserved: input.guards[index].audio_port(id),
                path: CStr::from_ptr(path).to_owned(),
                slot: index,
                product: slot.info.product,
                id,
                open,
                info,
                write,
                read,
                close,
            })
        }
    }

    pub(super) fn connect(&self) -> Option<Port> {
        #[cfg(target_os = "linux")]
        if let Some(file) = &self.reserved {
            // Pre-opened alongside the controller, checked against the
            // physical VID/PID and independent of SDL's input queue. Discard
            // old replies before starting this particular sound.
            let mut transport = Transport::Reserved(file.try_clone().ok()?);
            for _ in 0..128 {
                match transport.read(&mut [0; 128]) {
                    0 => break,
                    n if n < 0 => return None,
                    _ => {}
                }
            }
            return Some(Port {
                transport,
                mode: Mode::Idle,
                slot: self.slot,
                id: self.id,
                stream: Stream::default(),
            });
        }
        // SAFETY: Input drops all jobs before the loaded SDL library. The
        // handle is used and closed only by the thread which opened it.
        unsafe {
            let handle = NonNull::new((self.open)(self.path.as_ptr()))?;
            let port = Port {
                transport: Transport::Sdl {
                    handle,
                    write: self.write,
                    read: self.read,
                    close: self.close,
                },
                mode: Mode::Idle,
                slot: self.slot,
                id: self.id,
                stream: Stream::default(),
            };
            // A device node can be recycled between opening the gamepad and
            // starting a search. Reject a mismatched path or product before
            // sending even one report.
            let device = (self.info)(handle.as_ptr()).as_ref()?;
            if device.vendor != VALVE_VENDOR_ID
                || device.product != self.product
                || device.path.is_null()
                || self.path.as_c_str() != CStr::from_ptr(device.path)
            {
                return None;
            }
            Some(port)
        }
    }
}

impl Port {
    fn open(input: &Input, index: usize, id: u32) -> Option<Self> {
        Target::capture(input, index, id)?.connect()
    }

    pub(super) fn detach(&mut self) {
        self.mode = Mode::Idle;
    }

    pub(super) fn start(&mut self, format: u8) -> bool {
        if self.mode != Mode::Idle
            || !matches!(format, 8 | 9 | 11)
            || !self.send(&[0x86, 2, 2, format])
        {
            return false;
        }
        self.mode = Mode::Stream;
        true
    }

    pub(super) fn packet(&mut self, packet: &[u8; 64]) -> bool {
        if packet[0] != 0x88
            || !(1..=31).contains(&packet[1])
            || self.mode != Mode::Stream
            || !self.send(packet)
        {
            return false;
        }
        self.stream.sent = true;
        true
    }

    fn send(&mut self, packet: &[u8]) -> bool {
        self.transport.send(packet)
    }

    pub(super) fn feedback(&mut self) -> Buffer {
        // This is a second handle, never the one SDL uses to read buttons.
        // Bound draining even on a noisy device. Some transports supply no
        // buffer reports. They still use the sample clock for pacing.
        let mut bytes = [0u8; 128];
        for _ in 0..32 {
            let n = self.transport.read(&mut bytes);
            if n < 0 {
                return Buffer::Failed;
            }
            if n == 0 {
                break;
            }
            if n < 3 || bytes[0] != 0x44 {
                continue;
            }
            if !self.stream.feedback(bytes[1], bytes[2]) {
                // Rejected, stopped, or in use. Leave other streams alone.
                self.mode = Mode::Idle;
                return Buffer::Failed;
            }
        }
        if self.stream.full != 0 {
            Buffer::Full
        } else {
            Buffer::Ready
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        if self.mode == Mode::Stream {
            // A quick Steam press or Close can beat the first audio packet.
            // Honor an already queued rejection before sending our stop.
            self.feedback();
        }
        match self.mode {
            Mode::Script => {
                self.send(&[0x82, 2, 0, 0]);
            }
            Mode::Stream => {
                self.send(&[0x86, 1, 2, 0]);
            }
            Mode::Idle => {}
        }
    }
}

impl Input {
    pub(crate) fn chime(&mut self, slot: usize, id: u32, script: u8, gain: i8) -> bool {
        if !matches!(script, 0x03 | 0x0c | 0x0d) || !(-14..=0).contains(&gain) {
            return false;
        }
        if self.chime_port.is_none() {
            self.chime_port = Port::open(self, slot, id);
        }
        let Some(port) = self.chime_port.as_mut() else {
            return false;
        };
        if port.slot != slot
            || port.id != id
            || port.mode == Mode::Stream
            || !port.send(&[0x85, 2, script, gain as u8])
        {
            return false;
        }
        port.mode = Mode::Script;
        true
    }

    pub(crate) fn start_clip(&mut self, slot: usize, id: u32, format: u8) -> bool {
        if !matches!(format, 8 | 9 | 11) || self.chime_port.is_some() {
            return false;
        }
        let Some(mut port) = Port::open(self, slot, id) else {
            return false;
        };
        if !port.start(format) {
            return false;
        }
        self.chime_port = Some(port);
        true
    }

    pub(crate) fn clip_buffer(&mut self) -> Buffer {
        self.chime_port
            .as_mut()
            .map_or(Buffer::Failed, Port::feedback)
    }

    pub(crate) fn clip_packet(&mut self, packet: &[u8; 64]) -> bool {
        let Some(port) = self.chime_port.as_mut() else {
            return false;
        };
        port.packet(packet)
    }

    pub(crate) fn end_chime(&mut self) {
        if let Some(mut port) = self.chime_port.take()
            && self.slot_id(port.slot) != Some(port.id)
        {
            // A different physical pad may already occupy this receiver slot.
            port.detach();
        }
    }

    pub(crate) fn buzz(&mut self, index: usize, id: u32, amplitude: u16, duration: u32) -> bool {
        let Some(pad) = self.core.slots.get(index).and_then(Option::as_ref) else {
            return false;
        };
        // SAFETY: only the SDL thread can remove this handle.
        pad.id == id
            && unsafe {
                (self.core.backend.fns.rumble_gamepad)(
                    pad.handle,
                    amplitude,
                    amplitude,
                    duration.min(500),
                )
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_backpressure_respects_each_motor_and_stream_ownership() {
        let mut stream = Stream::default();
        assert!(stream.feedback(0, 2)); // old stop before the first packet
        assert!(stream.feedback(0, 0x20));
        assert!(stream.feedback(1, 8));
        assert!(stream.feedback(0, 4));
        assert_eq!(stream.full, 2);
        assert!(stream.feedback(0, 1));
        assert!(stream.feedback(1, 4));
        assert_eq!(stream.full, 1);
        assert!(stream.feedback(0, 4));
        assert_eq!(stream.full, 0);
        assert!(stream.feedback(3, 0x40)); // trackpad, not the internal motors
        assert!(!stream.feedback(0, 0x40));
        assert!(!stream.feedback(1, 0x10));
        stream.sent = true;
        assert!(!stream.feedback(1, 2));
    }
}

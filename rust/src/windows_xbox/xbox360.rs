//! Xbox 360 virtual controller descriptors, input encoding, and rumble decoding.
//!
//! Upstream credits:
//! - SISR v0.6.2 and VIIPER v0.9.0: copyright 2025-2026 Peter Repukat (Alia5), GPL-3.0-or-later.
//! - PadRelay modifications: copyright 2026 PadRelay contributors, GPL-3.0-or-later.

/// Xbox 360 wired controller USB vendor/product IDs.
pub const XBOX360_VID: u16 = 0x045e;
pub const XBOX360_PID: u16 = 0x028e;
pub const XBOX360_BCD_DEVICE: u16 = 0x0114;
pub const XBOX360_SPEED_FULL: u32 = 2;
pub const XBOX360_NUM_INTERFACES: u8 = 4;
pub const XBOX360_REPORT_LEN: usize = 20;
pub const XBOX360_EP1_IN_INTERVAL_MS: u64 = 4;

// Xbox 360 XInput-compatible wire button bitmasks.
pub const BTN_DPAD_UP: u16 = 0x0001;
pub const BTN_DPAD_DOWN: u16 = 0x0002;
pub const BTN_DPAD_LEFT: u16 = 0x0004;
pub const BTN_DPAD_RIGHT: u16 = 0x0008;
pub const BTN_START: u16 = 0x0010;
pub const BTN_BACK: u16 = 0x0020;
pub const BTN_L_THUMB: u16 = 0x0040;
pub const BTN_R_THUMB: u16 = 0x0080;
pub const BTN_L_SHOULDER: u16 = 0x0100;
pub const BTN_R_SHOULDER: u16 = 0x0200;
pub const BTN_GUIDE: u16 = 0x0400;
pub const BTN_A: u16 = 0x1000;
pub const BTN_B: u16 = 0x2000;
pub const BTN_X: u16 = 0x4000;
pub const BTN_Y: u16 = 0x8000;

// PadRelay output button bit positions (bit 0 unused, bits 1..=17 active).
pub const BIT_XBOX_A: u64 = 1 << 1;
pub const BIT_XBOX_B: u64 = 1 << 2;
pub const BIT_XBOX_X: u64 = 1 << 3;
pub const BIT_XBOX_Y: u64 = 1 << 4;
pub const BIT_XBOX_LB: u64 = 1 << 5;
pub const BIT_XBOX_RB: u64 = 1 << 6;
pub const BIT_XBOX_LS: u64 = 1 << 7;
pub const BIT_XBOX_RS: u64 = 1 << 8;
pub const BIT_XBOX_BACK: u64 = 1 << 9;
pub const BIT_XBOX_START: u64 = 1 << 10;
pub const BIT_XBOX_GUIDE: u64 = 1 << 11;
pub const BIT_XBOX_UP: u64 = 1 << 12;
pub const BIT_XBOX_DOWN: u64 = 1 << 13;
pub const BIT_XBOX_LEFT: u64 = 1 << 14;
pub const BIT_XBOX_RIGHT: u64 = 1 << 15;
pub const BIT_XBOX_LT: u64 = 1 << 16;
pub const BIT_XBOX_RT: u64 = 1 << 17;

const BUTTON_MAP: [(u64, u16); 15] = [
    (BIT_XBOX_A, BTN_A),
    (BIT_XBOX_B, BTN_B),
    (BIT_XBOX_X, BTN_X),
    (BIT_XBOX_Y, BTN_Y),
    (BIT_XBOX_LB, BTN_L_SHOULDER),
    (BIT_XBOX_RB, BTN_R_SHOULDER),
    (BIT_XBOX_LS, BTN_L_THUMB),
    (BIT_XBOX_RS, BTN_R_THUMB),
    (BIT_XBOX_BACK, BTN_BACK),
    (BIT_XBOX_START, BTN_START),
    (BIT_XBOX_GUIDE, BTN_GUIDE),
    (BIT_XBOX_UP, BTN_DPAD_UP),
    (BIT_XBOX_DOWN, BTN_DPAD_DOWN),
    (BIT_XBOX_LEFT, BTN_DPAD_LEFT),
    (BIT_XBOX_RIGHT, BTN_DPAD_RIGHT),
];

/// Logical Xbox 360 input state (Y positive up, triggers 0..=255).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputState {
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

impl InputState {
    pub const NEUTRAL: Self = Self {
        buttons: 0,
        lt: 0,
        rt: 0,
        lx: 0,
        ly: 0,
        rx: 0,
        ry: 0,
    };

    /// Encodes PadRelay button bits (`1..=17`, bit `0` unused) and SDL-ordered
    /// axes `[LX, LY, RX, RY, LT, RT]` (Y positive down) into an Xbox 360 state.
    pub fn from_padrelay(buttons: u64, axes: [i16; 6]) -> Self {
        let mut mask = 0u16;
        for &(bit, xbox_bit) in &BUTTON_MAP {
            if (buttons & bit) != 0 {
                mask |= xbox_bit;
            }
        }
        let mut lt = sdl_trigger_to_xbox(axes[4]);
        let mut rt = sdl_trigger_to_xbox(axes[5]);
        if (buttons & BIT_XBOX_LT) != 0 {
            lt = 255;
        }
        if (buttons & BIT_XBOX_RT) != 0 {
            rt = 255;
        }
        Self {
            buttons: mask,
            lt,
            rt,
            lx: axes[0],
            ly: invert_stick_y(axes[1]),
            rx: axes[2],
            ry: invert_stick_y(axes[3]),
        }
    }

    /// Builds the 20-byte wired Xbox 360 USB interrupt IN report.
    pub fn build_report(&self) -> [u8; XBOX360_REPORT_LEN] {
        let mut report = [0u8; XBOX360_REPORT_LEN];
        report[0] = 0x00; // Report ID
        report[1] = 0x14; // Payload length (20)
        report[2..4].copy_from_slice(&self.buttons.to_le_bytes());
        report[4] = self.lt;
        report[5] = self.rt;
        report[6..8].copy_from_slice(&self.lx.to_le_bytes());
        report[8..10].copy_from_slice(&self.ly.to_le_bytes());
        report[10..12].copy_from_slice(&self.rx.to_le_bytes());
        report[12..14].copy_from_slice(&self.ry.to_le_bytes());
        report
    }
}

pub fn invert_stick_y(v: i16) -> i16 {
    // The signed halves have 32768 and 32767 steps. Reflect the
    // normalized value, rounding once. Beyond half travel the closest
    // sample is -v - 1. Complementing also handles i16::MIN exactly.
    if (-16384..16384).contains(&v) { -v } else { !v }
}

pub fn sdl_trigger_to_xbox(v: i16) -> u8 {
    if v <= 0 {
        return 0;
    }
    let max = i32::from(i16::MAX);
    ((i32::from(v) * 255 + max / 2) / max) as u8
}

/// Parses an Xbox 360 EP1 OUT packet for an 8-byte rumble command and returns
/// `(low, high)` motor magnitudes scaled to `0..=65535`.
pub fn parse_rumble_packet(out: &[u8]) -> Option<(u16, u16)> {
    if out.len() >= 8 && out[0] == 0x00 && out[1] == 0x08 {
        Some(scale_rumble(out[3], out[4]))
    } else {
        None
    }
}

pub fn scale_rumble(left_motor: u8, right_motor: u8) -> (u16, u16) {
    (u16::from(left_motor) * 257, u16::from(right_motor) * 257)
}

/// Standard USB device descriptor (18 bytes) for wired Xbox 360 controller.
pub const DEVICE_DESCRIPTOR: [u8; 18] = [
    18,   // bLength
    0x01, // bDescriptorType (DEVICE)
    0x00, // bcdUSB low (0x0200)
    0x02, // bcdUSB high
    0xff, // bDeviceClass
    0xff, // bDeviceSubClass
    0xff, // bDeviceProtocol
    0x08, // bMaxPacketSize0
    0x5e, // idVendor low (0x045e)
    0x04, // idVendor high
    0x8e, // idProduct low (0x028e)
    0x02, // idProduct high
    0x14, // bcdDevice low (0x0114)
    0x01, // bcdDevice high
    0x01, // iManufacturer
    0x02, // iProduct
    0x03, // iSerialNumber
    0x01, // bNumConfigurations
];

const IFACE0_CLASS_DESC: [u8; 17] = [
    17, 0x21, 0x00, 0x01, 0x01, 0x25, 0x81, 0x14, 0x00, 0x00, 0x00, 0x00, 0x13, 0x01, 0x08, 0x00,
    0x00,
];

const IFACE1_CLASS_DESC: [u8; 27] = [
    27, 0x21, 0x00, 0x01, 0x01, 0x01, 0x82, 0x40, 0x01, 0x02, 0x20, 0x16, 0x83, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x16, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

const IFACE2_CLASS_DESC: [u8; 9] = [9, 0x21, 0x00, 0x01, 0x01, 0x22, 0x84, 0x07, 0x00];

const IFACE3_CLASS_DESC: [u8; 6] = [6, 0x41, 0x00, 0x01, 0x01, 0x03];

/// Standard gamepad capabilities response for vendor control request
/// `bmRequestType = 0xC1, bRequest = 0x01, wValue = 0x0100`.
const XBOX360_CAPABILITIES_REPORT: [u8; 20] = [
    0x00, 0x14, // report ID, size
    0xFF, 0xFF, // all buttons supported
    0xFF, // LT
    0xFF, // RT
    0xFF, 0x7F, // LX
    0xFF, 0x7F, // LY
    0xFF, 0x7F, // RX
    0xFF, 0x7F, // RY
    0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, // vibration motor capabilities
];

/// Builds the full USB configuration descriptor matching VIIPER's Xbox 360 layout.
pub fn build_config_descriptor() -> Vec<u8> {
    let mut buf = Vec::with_capacity(153);
    // Configuration descriptor header (9 bytes; wTotalLength patched below).
    buf.extend_from_slice(&[
        9,
        0x02,
        0x00,
        0x00,
        XBOX360_NUM_INTERFACES,
        0x01, // bConfigurationValue
        0x00, // iConfiguration
        0x80, // bmAttributes (bus-powered)
        50,   // bMaxPower (100mA)
    ]);

    // Interface 0: ff/5d/01 with 2 interrupt endpoints.
    buf.extend_from_slice(&[9, 0x04, 0x00, 0x00, 0x02, 0xff, 0x5d, 0x01, 0x00]);
    buf.extend_from_slice(&IFACE0_CLASS_DESC);
    buf.extend_from_slice(&[7, 0x05, 0x81, 0x03, 0x20, 0x00, 0x04]);
    buf.extend_from_slice(&[7, 0x05, 0x01, 0x03, 0x20, 0x00, 0x08]);

    // Interface 1: ff/5d/03 with 4 interrupt endpoints.
    buf.extend_from_slice(&[9, 0x04, 0x01, 0x00, 0x04, 0xff, 0x5d, 0x03, 0x00]);
    buf.extend_from_slice(&IFACE1_CLASS_DESC);
    buf.extend_from_slice(&[7, 0x05, 0x82, 0x03, 0x20, 0x00, 0x02]);
    buf.extend_from_slice(&[7, 0x05, 0x02, 0x03, 0x20, 0x00, 0x04]);
    buf.extend_from_slice(&[7, 0x05, 0x83, 0x03, 0x20, 0x00, 0x40]);
    buf.extend_from_slice(&[7, 0x05, 0x03, 0x03, 0x20, 0x00, 0x10]);

    // Interface 2: ff/5d/02 with 1 interrupt endpoint.
    buf.extend_from_slice(&[9, 0x04, 0x02, 0x00, 0x01, 0xff, 0x5d, 0x02, 0x00]);
    buf.extend_from_slice(&IFACE2_CLASS_DESC);
    buf.extend_from_slice(&[7, 0x05, 0x84, 0x03, 0x20, 0x00, 0x10]);

    // Interface 3: ff/fd/13 with 0 endpoints.
    buf.extend_from_slice(&[9, 0x04, 0x03, 0x00, 0x00, 0xff, 0xfd, 0x13, 0x04]);
    buf.extend_from_slice(&IFACE3_CLASS_DESC);

    let total_len = buf.len() as u16;
    buf[2..4].copy_from_slice(&total_len.to_le_bytes());
    buf
}

/// Encodes a UTF-8 string into a USB string descriptor (bLength, 0x03, UTF-16LE).
pub fn encode_string_descriptor(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let byte_len = 2 + units.len() * 2;
    let mut out = Vec::with_capacity(byte_len);
    out.push(byte_len as u8);
    out.push(0x03);
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// Encodes the USB string descriptor for a given index and per-slot serial string.
pub fn string_descriptor(index: u8, serial: &str) -> Option<Vec<u8>> {
    match index {
        0 => Some(vec![0x04, 0x03, 0x09, 0x04]), // LangID: en-US (0x0409)
        1 => Some(encode_string_descriptor("\u{00A9}Microsoft Corporation")),
        2 => Some(encode_string_descriptor("VIIPER Controller")),
        3 => Some(encode_string_descriptor(serial)),
        _ => None,
    }
}

/// Handles EP0 standard and Xbox 360 vendor control transfers.
pub fn handle_control_transfer(setup: [u8; 8], serial: &str) -> Vec<u8> {
    let bm_request_type = setup[0];
    let b_request = setup[1];
    let w_value = u16::from_le_bytes([setup[2], setup[3]]);
    let w_index = u16::from_le_bytes([setup[4], setup[5]]);
    let w_length = usize::from(u16::from_le_bytes([setup[6], setup[7]]));

    let mut data: Vec<u8> = match (bm_request_type, b_request) {
        // GET_STATUS
        (_, 0x00) => vec![0x00, 0x00],
        // SET_ADDRESS / SET_CONFIGURATION
        (0x00, 0x05 | 0x09) => return Vec::new(),
        // GET_CONFIGURATION
        (0x80, 0x08) => vec![0x01],
        // GET_DESCRIPTOR (device)
        (0x80, 0x06) => {
            let desc_type = (w_value >> 8) as u8;
            let desc_index = (w_value & 0xff) as u8;
            match desc_type {
                0x01 => DEVICE_DESCRIPTOR.to_vec(),
                0x02 => build_config_descriptor(),
                0x03 => string_descriptor(desc_index, serial).unwrap_or_default(),
                _ => Vec::new(),
            }
        }
        // GET_DESCRIPTOR (interface class-specific)
        (0x81, 0x06) => {
            let desc_type = (w_value >> 8) as u8;
            let iface = (w_index & 0xff) as u8;
            match (iface, desc_type) {
                (0, 0x21) => IFACE0_CLASS_DESC.to_vec(),
                (1, 0x21) => IFACE1_CLASS_DESC.to_vec(),
                (2, 0x21) => IFACE2_CLASS_DESC.to_vec(),
                (3, 0x41) => IFACE3_CLASS_DESC.to_vec(),
                _ => Vec::new(),
            }
        }
        // Xbox 360 vendor capabilities query
        (0xC1, 0x01) if w_value == 0x0100 => XBOX360_CAPABILITIES_REPORT.to_vec(),
        _ => Vec::new(),
    };

    if data.len() > w_length {
        data.truncate(w_length);
    }
    data
}

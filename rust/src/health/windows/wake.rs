//! On-demand, read-only wake diagnostics. Match the Valve hardware IDs,
//! never the display name shared with unrelated HID devices.
use crate::{
    health::{Line, State},
    input::{DeviceInfo, is_steam_controller},
};
use std::{collections::BTreeSet, sync::Mutex};

const HARDWARE_ID: u32 = 0x8000_0000;
const PRESENT: u32 = 0x2000_0000;
const WAKE_ENABLED: u32 = 0x0800_0000;
const WAKE_PROGRAMMABLE: u32 = 0x0400_0000;
const ERROR_NO_MORE_ITEMS: i32 = 259;

#[link(name = "powrprof")]
unsafe extern "system" {
    fn DevicePowerOpen(flags: u32) -> u8;
    fn DevicePowerClose() -> u8;
    fn DevicePowerEnumDevices(
        index: u32,
        filter: u32,
        caps: u32,
        buf: *mut u8,
        bytes: *mut u32,
    ) -> u8;
}

fn connection(id: &str) -> Option<&'static str> {
    let id = id.to_ascii_uppercase();
    let (_, device) = id.split_once('\\')?;
    // HID over GATT uses the short VID source prefix. Classic Bluetooth
    // and USB hardware IDs use different separators and prefix lengths.
    let product = device
        .strip_prefix("VID_28DE&PID_")
        .or_else(|| device.split_once("_VID&0228DE_PID&").map(|(_, pid)| pid))
        .or_else(|| device.split_once("_VID&000228DE_PID&").map(|(_, pid)| pid))?;
    let pid = product.split(['&', '_', '\\']).next()?;
    if pid.len() != 4 {
        return None;
    }
    let product = u16::from_str_radix(pid, 16).ok()?;
    is_steam_controller(0x28de, product).then(|| {
        DeviceInfo {
            product,
            ..Default::default()
        }
        .connection()
    })
}

fn devices(filter: u32) -> Option<BTreeSet<&'static str>> {
    let mut found = BTreeSet::new();
    let mut id = [0u16; 4096];
    for index in 0..4096 {
        let mut bytes = size_of_val(&id) as u32;
        // SAFETY: DevicePowerOpen succeeded. The aligned buffer lives through
        // the call. Its size is passed in bytes as required by powrprof.
        if unsafe {
            DevicePowerEnumDevices(
                index,
                HARDWARE_ID | PRESENT | filter,
                0,
                id.as_mut_ptr().cast(),
                &mut bytes,
            )
        } == 0
        {
            return (std::io::Error::last_os_error().raw_os_error() == Some(ERROR_NO_MORE_ITEMS))
                .then_some(found);
        }
        let data = id.get(..bytes as usize / 2)?;
        let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
        if let Some(name) = connection(&String::from_utf16_lossy(&data[..end])) {
            found.insert(name);
        }
    }
    None
}

fn line(name: &str, enabled: bool, programmable: bool) -> Line {
    let detail = if enabled {
        "Windows lists a matching device as wake-enabled. Try Sleep, then press Steam. Your hardware decides whether the button can wake this PC."
    } else if programmable {
        "Windows lists a matching device with wake turned off. In Device Manager, check its Power Management tab for “Allow this device to wake the computer”."
    } else if name == "Bluetooth" {
        "Check the Bluetooth adapter’s Power Management tab in Device Manager. If it has no wake setting, try a puck on a direct USB port."
    } else {
        "Windows lists no wake control for this connection. Try a direct motherboard port and check USB wake support in firmware. Use Sleep for the test."
    };
    Line {
        title: format!("Wake from sleep · {name} (Experimental)"),
        detail: detail.into(),
        state: State::Info,
    }
}

fn scan_open() -> Option<Vec<Line>> {
    let present = devices(0)?;
    if present.is_empty() {
        return Some(vec![]);
    }
    let armed = devices(WAKE_ENABLED)?;
    let configurable = devices(WAKE_PROGRAMMABLE)?;
    Some(
        present
            .into_iter()
            .map(|name| line(name, armed.contains(name), configurable.contains(name)))
            .collect(),
    )
}

pub(super) fn scan() -> Vec<Line> {
    // DevicePowerOpen/Close share process state. Only setup scans call here.
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: zero flags initialize the process-local device list.
    if unsafe { DevicePowerOpen(0) } != 0 {
        let result = scan_open();
        // SAFETY: each successful open is paired with one close under LOCK.
        unsafe {
            DevicePowerClose();
        }
        if let Some(lines) = result {
            return lines;
        }
    }
    vec![Line {
        state: State::Info,
        title: "Wake from sleep (Experimental)".into(),
        detail: "Windows couldn’t report wake settings. Reconnect the controller and choose Check again.".into(),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_only_supported_physical_transports() {
        assert_eq!(connection(r"USB\VID_28DE&PID_1304&REV_0001"), Some("Puck"));
        assert_eq!(connection(r"HID\vid_28de&pid_1305&mi_00"), Some("Puck"));
        assert_eq!(connection(r"HID\VID_28DE&PID_1302"), Some("USB-C"));
        assert_eq!(
            connection(r"HID\{uuid}_VID&000228DE_PID&1303_REV&0001"),
            Some("Bluetooth")
        );
        assert_eq!(
            connection(
                r"HID\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&0228de_PID&1303_REV&0001"
            ),
            Some("Bluetooth")
        );
        for id in [
            r"USB\VID_28DE&PID_13040",
            r"HID\VID_28DE&PID_11FF",
            r"USB\VID_045E&PID_1304",
            "HID Keyboard Device",
        ] {
            assert_eq!(connection(id), None);
        }
    }

    #[test]
    fn wake_is_advisory_even_when_armed() {
        let armed = line("Puck", true, true);
        assert_eq!(armed.state, State::Info);
        assert!(armed.detail.contains("Sleep"));
        assert!(line("Puck", false, true).detail.contains("Device Manager"));
        assert!(line("Bluetooth", false, false).detail.contains("adapter"));
        assert!(line("USB-C", false, false).detail.contains("firmware"));
    }
}

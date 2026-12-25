//! On-demand Windows wake checks and opt-in setup. Match Valve hardware IDs,
//! never the display name shared with unrelated HID devices.
use crate::{
    health::{Line, State},
    input::{DeviceInfo, is_steam_controller},
    signin::manage,
};
use std::{collections::BTreeSet, sync::Mutex};

use windows_sys::Win32::System::Power::{
    DEVICEPOWER_FILTER_DEVICES_PRESENT as PRESENT, DEVICEPOWER_FILTER_WAKEENABLED as WAKE_ENABLED,
    DEVICEPOWER_FILTER_WAKEPROGRAMMABLE as WAKE_PROGRAMMABLE,
    DEVICEPOWER_HARDWAREID as HARDWARE_ID, DEVICEPOWER_SET_WAKEENABLED, DevicePowerClose,
    DevicePowerEnumDevices, DevicePowerOpen, DevicePowerSetDeviceState, GetPwrCapabilities,
    SYSTEM_POWER_CAPABILITIES,
};
const ERROR_NO_MORE_ITEMS: i32 = 259;
const NO_SLEEP: &str = "Windows reports no sleep mode on this PC. Check Sleep in Power Options or your motherboard settings.";
const UNVERIFIED: &str =
    "Windows couldn’t verify wake for every controller. Check again or use Device Manager.";

fn supports_sleep(caps: &SYSTEM_POWER_CAPABILITIES) -> bool {
    caps.SystemS1 || caps.SystemS2 || caps.SystemS3 || caps.AoAc
}

fn connection(id: &str) -> Option<&'static str> {
    let id = id.to_ascii_uppercase();
    let (bus, device) = id.split_once('\\')?;
    if !matches!(bus, "USB" | "HID" | "BTHENUM" | "BTHLEDEVICE") {
        return None;
    }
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

fn devices(filter: u32) -> Option<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let mut id = [0u16; 4096];
    for index in 0..4096 {
        let mut bytes = size_of_val(&id) as u32;
        // SAFETY: DevicePowerOpen succeeded. The aligned buffer lives through
        // the call. Its size is passed in bytes as required by powrprof.
        if !unsafe {
            DevicePowerEnumDevices(
                index,
                HARDWARE_ID | PRESENT | filter,
                0,
                id.as_mut_ptr().cast(),
                &mut bytes,
            )
        } {
            return (std::io::Error::last_os_error().raw_os_error() == Some(ERROR_NO_MORE_ITEMS))
                .then_some(found);
        }
        let data = id.get(..bytes as usize / 2)?;
        let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
        let id = String::from_utf16(&data[..end]).ok()?.to_ascii_uppercase();
        if connection(&id).is_some() {
            found.insert(id);
        }
    }
    None
}

fn line(name: &str, enabled: bool, programmable: bool) -> Line {
    let detail = if enabled {
        "Windows lists a matching device as wake-enabled. Try Sleep, then press Steam. Your hardware decides whether the button can wake this PC."
    } else if programmable {
        "Choose Enable wake in Settings → Experimental, or check Power Management in Device Manager."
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

struct Devices {
    present: BTreeSet<String>,
    armed: BTreeSet<String>,
    programmable: BTreeSet<String>,
}

impl Devices {
    fn targets(&self) -> BTreeSet<String> {
        self.present
            .intersection(&self.programmable)
            .filter(|id| !self.armed.contains(*id))
            .cloned()
            .collect()
    }

    fn connections(&self, ids: &BTreeSet<String>) -> BTreeSet<&'static str> {
        self.present
            .intersection(ids)
            .filter_map(|id| connection(id))
            .collect()
    }

    fn verified(&self, requested: &BTreeSet<String>) -> bool {
        !requested.is_empty()
            && requested.is_subset(&self.present)
            && requested.is_subset(&self.armed)
    }
}

const UNAVAILABLE: &str =
    "Windows couldn’t report wake settings. Reconnect the controller and check again.";

fn with_devices<T>(action: impl FnOnce(&Devices) -> T) -> Result<T, String> {
    // DevicePowerOpen/Close share process state with the read-only setup check.
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut caps = SYSTEM_POWER_CAPABILITIES::default();
    // SAFETY: the SDK supplies the complete output buffer layout.
    if !unsafe { GetPwrCapabilities(&mut caps) } {
        return Err(UNAVAILABLE.into());
    }
    if !supports_sleep(&caps) {
        return Err(NO_SLEEP.into());
    }
    // SAFETY: zero flags initialize the process-local device list.
    if !unsafe { DevicePowerOpen(0) } {
        return Err(UNAVAILABLE.into());
    }
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            // SAFETY: one close per successful open under LOCK.
            unsafe {
                DevicePowerClose();
            }
        }
    }
    let _close = Close;
    Ok(action(&Devices {
        present: devices(0).ok_or(UNAVAILABLE)?,
        armed: devices(WAKE_ENABLED).ok_or(UNAVAILABLE)?,
        programmable: devices(WAKE_PROGRAMMABLE).ok_or(UNAVAILABLE)?,
    }))
}

pub(crate) fn scan() -> Vec<Line> {
    with_devices(|devices| {
        let armed = devices.connections(&devices.armed);
        let programmable = devices.connections(&devices.programmable);
        devices
            .connections(&devices.present)
            .into_iter()
            .map(|name| line(name, armed.contains(name), programmable.contains(name)))
            .collect()
    })
    .unwrap_or_else(|detail| {
        vec![Line {
            state: State::Info,
            title: "Wake from sleep (Experimental)".into(),
            detail,
        }]
    })
}

pub struct Status {
    pub detail: String,
    pub can_enable: bool,
}

fn status(devices: &Devices) -> Status {
    let targets = devices.targets();
    let can_enable = !targets.is_empty();
    let names = |ids| {
        devices
            .connections(ids)
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ")
    };
    let armed = names(&devices.armed);
    let detail = if can_enable {
        format!(
            "{} · Windows offers a wake setting. Enable it with administrator approval, then test the Steam button.",
            names(&targets)
        )
    } else if !armed.is_empty() {
        format!(
            "{armed} · Wake is enabled in Windows. Put the PC to sleep, then press Steam to test it."
        )
    } else if devices.present.is_empty() {
        "Connect the puck or controller, then check again.".into()
    } else if devices.connections(&devices.present).contains("Bluetooth") {
        "Wake depends on the Bluetooth adapter. Try the puck in a motherboard USB port.".into()
    } else {
        "Windows offers no wake setting for this connection. Try a motherboard USB port.".into()
    };
    Status { detail, can_enable }
}

pub fn check() -> Result<Status, String> {
    with_devices(status)
}

fn enable() -> Result<(), String> {
    // No command-line device selector. Even the admin process must discover
    // its own targets immediately before the write.
    let requested = with_devices(|devices| {
        let targets = devices.targets();
        for id in &targets {
            let wide: Vec<_> = id.encode_utf16().chain(Some(0)).collect();
            // SAFETY: terminated ID from this open list. SetData is reserved.
            unsafe {
                DevicePowerSetDeviceState(
                    wide.as_ptr(),
                    DEVICEPOWER_SET_WAKEENABLED,
                    std::ptr::null(),
                );
            }
        }
        targets
    })?;
    // An open list can be stale. Only a fresh read of the same IDs counts.
    if !with_devices(|devices| devices.verified(&requested))? {
        return Err(UNVERIFIED.into());
    }
    Ok(())
}

pub fn enable_from_ui(owner: isize) -> Result<(), String> {
    if !check()?.can_enable {
        return Err("No connected controller needs wake setup. Check again.".into());
    }
    if manage::is_elevated() {
        enable()
    } else if manage::elevated_cli("wake enable", owner)? == 0 {
        Ok(())
    } else {
        Err(UNVERIFIED.into())
    }
}

pub(crate) fn cli(action: &str) -> Result<String, String> {
    match action {
        "status" => (),
        "enable" if manage::is_elevated() => enable()?,
        "enable" => return Err("Enabling controller wake needs administrator approval.".into()),
        _ => return Err("Use wake status or wake enable.".into()),
    }
    let detail = match check() {
        Ok(status) => status.detail,
        Err(e) if e == NO_SLEEP => e,
        Err(e) => return Err(e),
    };
    Ok(format!("Wake from sleep · {detail}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hibernate_or_soft_off_alone_cannot_enable_sleep_wake() {
        let mut caps = SYSTEM_POWER_CAPABILITIES {
            SystemS4: true,
            SystemS5: true,
            ..Default::default()
        };
        assert!(!supports_sleep(&caps));
        caps.AoAc = true;
        assert!(supports_sleep(&caps));
        caps.AoAc = false;
        caps.SystemS3 = true;
        assert!(supports_sleep(&caps));
    }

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
            r"ROOT\VID_28DE&PID_1304",
            "HID Keyboard Device",
        ] {
            assert_eq!(connection(id), None);
        }
    }

    #[test]
    fn only_arm_pending_present_ids_and_verify_each_interface() {
        let puck = |n| format!(r"HID\VID_28DE&PID_1304&MI_{n:02}");
        let mut devices = Devices {
            present: [puck(0), puck(1), puck(2)].into(),
            armed: [puck(0)].into(),
            programmable: [puck(0), puck(1), puck(3)].into(),
        };
        let targets = devices.targets();
        assert_eq!(targets, [puck(1)].into());
        assert!(status(&devices).can_enable);
        assert!(!devices.verified(&targets));
        devices.armed.insert(puck(1));
        assert!(devices.verified(&targets));
        assert!(!status(&devices).can_enable);
        devices.present.clear();
        assert!(!devices.verified(&targets));
        assert!(status(&devices).detail.contains("Connect"));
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

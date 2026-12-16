//! Read-only Linux diagnostics for /dev/uinput and Valve 2026 Steam Controller (Triton) hidraw permissions.
//!
//! Uses only safe metadata, sysfs text reads, and `access(R_OK | W_OK)` checks.
//! Never opens `/dev/uinput` or `/dev/hidraw*`, never sends ioctls, never writes
//! to devices, and never spawns external commands.

use std::fs;
use std::io::Read;
use std::path::Path;

use crate::health::{Line, State};

const VALVE_VENDOR_ID: u32 = 0x28de;
const TRITON_PRODUCT_IDS: &[u32] = &[
    0x1302, // USB-C wired
    0x1303, // Bluetooth LE
    0x1304, // Proteus wireless puck
    0x1305, // Nereid wireless puck
];

const MAX_HIDRAW_ENTRIES: usize = 512;
const MAX_UEVENT_BYTES: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UinputStatus {
    Ready(&'static str),
    NoPermission(&'static str),
    Missing,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HidrawSummary {
    pub(crate) total: usize,
    pub(crate) blocked: usize,
}

pub(crate) fn inspect_uinput_with(
    primary: &Path,
    fallback: &Path,
    can_rw: impl Fn(&Path) -> bool,
) -> UinputStatus {
    let candidates: [(&Path, &'static str); 2] =
        [(primary, "/dev/uinput"), (fallback, "/dev/input/uinput")];
    for (path, label) in candidates {
        if fs::symlink_metadata(path).is_ok() {
            return if can_rw(path) {
                UinputStatus::Ready(label)
            } else {
                UinputStatus::NoPermission(label)
            };
        }
    }
    UinputStatus::Missing
}

pub(crate) fn evaluate_uinput(status: UinputStatus, udev_rules_present: bool) -> Line {
    match status {
        UinputStatus::Ready(label) => Line {
            title: "Virtual Xbox output ready".to_string(),
            detail: format!("{label} is accessible for virtual Xbox controller output."),
            state: State::Good,
        },
        UinputStatus::Missing => Line {
            title: "Virtual Xbox output unavailable".to_string(),
            detail: "/dev/uinput wasn't found, so games won't see a virtual Xbox controller. Load the kernel module with 'sudo modprobe uinput' and install PadRelay's udev rules (reinstall the system package or run 'sudo ./packaging/setup-udev.sh').".to_string(),
            state: State::Warning,
        },
        UinputStatus::NoPermission(label) => {
            let detail = if udev_rules_present {
                format!(
                    "Your user account doesn't have read/write access to {label} yet. PadRelay's udev rules are installed. Please log out and back in to apply session permissions."
                )
            } else {
                format!(
                    "Your user account doesn't have read/write access to {label}, so games won't see a virtual Xbox controller. Install PadRelay's udev rules once (reinstall the .deb/.rpm package or run 'sudo ./packaging/setup-udev.sh'), then log out and back in."
                )
            };
            Line {
                title: "Virtual Xbox output needs permission".to_string(),
                detail,
                state: State::Warning,
            }
        }
    }
}

pub(crate) fn parse_triton_uevent(content: &str) -> bool {
    for line in content.lines() {
        let trimmed = line.trim();
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        if !key.eq_ignore_ascii_case("HID_ID") {
            continue;
        }
        let mut parts = val.split(':');
        let (_bus, Some(vendor_hex), Some(product_hex), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(vendor) = u32::from_str_radix(vendor_hex.trim(), 16) else {
            continue;
        };
        let Ok(product) = u32::from_str_radix(product_hex.trim(), 16) else {
            continue;
        };
        if vendor == VALVE_VENDOR_ID && TRITON_PRODUCT_IDS.contains(&product) {
            return true;
        }
    }
    false
}

pub(crate) fn inspect_hidraw_tree(
    sys_hidraw: &Path,
    dev_root: &Path,
    can_rw: impl Fn(&Path) -> bool,
) -> HidrawSummary {
    let Ok(entries) = fs::read_dir(sys_hidraw) else {
        return HidrawSummary::default();
    };
    let mut summary = HidrawSummary::default();

    for entry in entries.take(MAX_HIDRAW_ENTRIES) {
        let Ok(entry) = entry else {
            continue;
        };
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix("hidraw") else {
            continue;
        };
        if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }

        let uevent_path = entry.path().join("device").join("uevent");
        let Ok(file) = fs::File::open(&uevent_path) else {
            continue;
        };
        let mut buf = Vec::new();
        if file
            .take(MAX_UEVENT_BYTES as u64)
            .read_to_end(&mut buf)
            .is_err()
        {
            continue;
        }
        let content = String::from_utf8_lossy(&buf);
        if !parse_triton_uevent(&content) {
            continue;
        }

        summary.total += 1;
        if !can_rw(&dev_root.join(name)) {
            summary.blocked += 1;
        }
    }

    summary
}

pub(crate) fn evaluate_hidraw(summary: HidrawSummary, udev_rules_present: bool) -> Line {
    if summary.total == 0 {
        let detail = if udev_rules_present {
            "No matching hidraw device was available to check. If your pad is missing, reconnect it and check again.".to_string()
        } else {
            "No matching hidraw device was available to check. If your pad is missing, reinstall the system package or run 'sudo ./packaging/setup-udev.sh' from the portable folder.".to_string()
        };
        return Line {
            title: "Controller permissions".to_string(),
            detail,
            state: State::Info,
        };
    }

    if summary.blocked == 0 {
        return Line {
            title: "Steam Controller access ready".to_string(),
            detail: "Connected 2026 Steam Controller hardware is accessible for reading."
                .to_string(),
            state: State::Good,
        };
    }

    let detail = if udev_rules_present {
        "A connected 2026 Steam Controller isn't accessible to your user account. PadRelay's udev rules are installed. Unplug and reconnect your controller or wireless puck (or re-pair Bluetooth).".to_string()
    } else {
        "A connected 2026 Steam Controller isn't accessible to your user account. Install PadRelay's udev rules once (reinstall the .deb/.rpm package or run 'sudo ./packaging/setup-udev.sh'), then unplug and reconnect your controller or puck.".to_string()
    };
    Line {
        title: "Steam Controller needs permission".to_string(),
        detail,
        state: State::Warning,
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn scan_linux(direct: bool) -> Vec<Line> {
    let rules_present = [
        "/etc/udev/rules.d",
        "/usr/lib/udev/rules.d",
        "/lib/udev/rules.d",
    ]
    .iter()
    .any(|base| {
        ["60-padrelay-next.rules", "60-padrelay.rules"]
            .iter()
            .any(|file| Path::new(base).join(file).is_file())
    });
    let uinput = inspect_uinput_with(
        Path::new("/dev/uinput"),
        Path::new("/dev/input/uinput"),
        path_rw_accessible,
    );
    if !direct {
        return vec![evaluate_uinput(uinput, rules_present)];
    }
    let hidraw = inspect_hidraw_tree(
        Path::new("/sys/class/hidraw"),
        Path::new("/dev"),
        path_rw_accessible,
    );
    vec![
        evaluate_uinput(uinput, rules_present),
        evaluate_hidraw(hidraw, rules_present),
        automatic_access(),
    ]
}

#[cfg(target_os = "linux")]
fn automatic_access() -> Line {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    // Do not activate the service, open a controller or create a test rule.
    // Only a Play session can confirm protection for an individual pad.
    let socket = fs::symlink_metadata("/run/padrelay-next-input.sock")
        .is_ok_and(|meta| meta.file_type().is_socket() && meta.uid() == 0);
    let detail = if !Path::new("/sys/fs/cgroup/cgroup.controllers").exists() {
        "Automatic protection needs cgroup v2. Choose only Xbox in the game or use Fix double input."
    } else if !socket {
        "The controller access service is unavailable. Reinstall the desktop package or run the portable setup script. Play can still send mapped input."
    } else {
        "The controller access service is installed. Choose Play before opening the game. Controller input shows the last result."
    };
    Line {
        title: "Double input protection".into(),
        detail: detail.into(),
        state: State::Info,
    }
}

#[cfg(target_os = "linux")]
fn path_rw_accessible(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(c_path.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
}

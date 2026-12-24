//! Read-only Windows diagnostics for the Xbox output driver.
//!
//! Never loads DLLs, opens devices, activates drivers, installs components, or
//! spawns external commands. Driver checks use SetupAPI and registry queries
//! (`KEY_QUERY_VALUE | KEY_WOW64_64KEY`).

#[cfg(any(test, feature = "legacy-bridge"))]
use std::fs;
use std::path::Path;

use crate::health::{Line, State};

#[cfg(windows)]
mod wake;

#[cfg(any(test, feature = "legacy-bridge"))]
pub(crate) const BRIDGE_DLL_NAME: &str = "PadRelayBridge.dll";

#[cfg(any(test, feature = "legacy-bridge"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BridgeStatus {
    Ready,
    Missing,
    InvalidFile,
    UnknownExeDir,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DriverStatus {
    pub(crate) installed: bool,
    pub(crate) version: Option<String>,
    pub(crate) disabled: bool,
    pub(crate) interface_present: bool,
}

#[cfg(any(test, feature = "legacy-bridge"))]
pub(crate) fn inspect_bridge_in_dir(exe_dir: Option<&Path>) -> BridgeStatus {
    let Some(dir) = exe_dir else {
        return BridgeStatus::UnknownExeDir;
    };
    let path = dir.join(BRIDGE_DLL_NAME);
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return BridgeStatus::Missing,
        Err(_) => return BridgeStatus::InvalidFile,
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return BridgeStatus::InvalidFile;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return BridgeStatus::InvalidFile;
        }
    }
    BridgeStatus::Ready
}

#[cfg(any(test, feature = "legacy-bridge"))]
pub(crate) fn evaluate_bridge(status: BridgeStatus) -> Line {
    match status {
        BridgeStatus::Ready => Line {
            title: "Windows Xbox bridge ready".to_string(),
            detail: format!(
                "{BRIDGE_DLL_NAME} is present next to PadRelay for virtual Xbox controller output."
            ),
            state: State::Good,
        },
        BridgeStatus::Missing => Line {
            title: "Windows Xbox bridge missing".to_string(),
            detail: format!(
                "{BRIDGE_DLL_NAME} wasn't found next to PadRelay, so virtual Xbox controller output isn't available. Reinstall or re-extract PadRelay so {BRIDGE_DLL_NAME} stays in the same folder as the app."
            ),
            state: State::Warning,
        },
        BridgeStatus::InvalidFile => Line {
            title: "Windows Xbox bridge invalid".to_string(),
            detail: format!(
                "{BRIDGE_DLL_NAME} next to PadRelay isn't a regular file and won't be loaded. Reinstall or re-extract PadRelay to restore it."
            ),
            state: State::Warning,
        },
        BridgeStatus::UnknownExeDir => Line {
            title: "Couldn't check Windows Xbox bridge".to_string(),
            detail: format!("Couldn't locate PadRelay's app folder to verify {BRIDGE_DLL_NAME}."),
            state: State::Info,
        },
    }
}

pub(crate) fn sanitize_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return None;
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub(crate) fn evaluate_driver(status: &DriverStatus) -> Line {
    let ver_note = status
        .version
        .as_deref()
        .and_then(sanitize_version)
        .map(|v| format!(" ({v})"))
        .unwrap_or_default();

    if !status.installed {
        return Line {
            title: crate::health::DRIVER_MISSING.to_string(),
            detail: "The usbip-win2 driver isn't installed, so games won't see a virtual Xbox controller. Run PadRelay Setup and choose Install for the driver. Restart Windows if prompted.".to_string(),
            state: State::Warning,
        };
    }

    if status.disabled {
        return Line {
            title: "Virtual controller driver disabled".to_string(),
            detail: format!(
                "The usbip-win2 driver{ver_note} is installed, but its Windows service is disabled. Enable the driver or repair the usbip-win2 installation, then restart Windows."
            ),
            state: State::Warning,
        };
    }

    if !status.interface_present {
        return Line {
            title: "Virtual controller driver unavailable".to_string(),
            detail: format!(
                "Windows has usbip-win2{ver_note} installed, but its virtual bus is offline. Restart Windows, then check setup again."
            ),
            state: State::Warning,
        };
    }
    Line {
        title: "Virtual controller driver ready".to_string(),
        detail: format!(
            "The usbip-win2 driver{ver_note} is installed and its virtual bus is active."
        ),
        state: State::Good,
    }
}

pub(crate) fn evaluate_signin(status: crate::signin::Status) -> Option<Line> {
    match status {
        crate::signin::Status::Unsupported
        | crate::signin::Status::DriverMissing
        | crate::signin::Status::Disabled => None,
        crate::signin::Status::Enabled => Some(Line {
            title: "Windows sign-in controller ready (Experimental)".to_string(),
            detail: "PadRelaySignIn is running. Turn on Start with your computer for desktop control. With normal controls, the right trackpad is the mouse and Quick opens the keyboard."
                .to_string(),
            state: State::Good,
        }),
        crate::signin::Status::Stopped => Some(Line {
            title: crate::health::SIGNIN_STOPPED.to_string(),
            detail: "The optional PadRelaySignIn service is installed, but not running. Choose Start service… to ask Windows for permission and start it."
                .to_string(),
            state: State::Warning,
        }),
        crate::signin::Status::NeedsUpdate => Some(Line {
            title: crate::health::SIGNIN_NEEDS_UPDATE.to_string(),
            detail: "The installed PadRelaySignIn service does not match this PadRelay copy, usually after an update. Choose Update service… to ask Windows for permission and copy this version."
                .to_string(),
            state: State::Warning,
        }),
    }
}

#[cfg(windows)]
pub(crate) fn scan_windows(_exe_dir: Option<&Path>) -> Vec<Line> {
    let mut lines = vec![
        #[cfg(feature = "legacy-bridge")]
        evaluate_bridge(inspect_bridge_in_dir(_exe_dir)),
        evaluate_driver(&probe_usbip_driver()),
    ];
    if let Some(signin_line) = evaluate_signin(crate::signin::status()) {
        lines.push(signin_line);
    }
    lines.extend(evaluate_legacy(legacy_installed()));
    lines.extend(wake::scan());
    lines
}

/// Read-only registry access (`KEY_QUERY_VALUE`) for the checks below.
#[cfg(windows)]
mod reg {
    use std::ffi::c_void;
    use std::ptr;

    type Hkey = *mut c_void;

    pub(super) const HKEY_CURRENT_USER: Hkey = (-2147483647isize) as Hkey; // sign-extended 0x80000001
    pub(super) const HKEY_LOCAL_MACHINE: Hkey = (-2147483646isize) as Hkey; // sign-extended 0x80000002
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_WOW64_64KEY: u32 = 0x0100;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    const REG_DWORD: u32 = 4;
    const ERROR_SUCCESS: i32 = 0;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            result: *mut Hkey,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    pub(super) struct RegKey(Hkey);
    impl Drop for RegKey {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    RegCloseKey(self.0);
                }
            }
        }
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn open_readonly(root: Hkey, sub_key: &str) -> Option<RegKey> {
        let wide = to_wide_nul(sub_key);
        let mut hkey: Hkey = ptr::null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                root,
                wide.as_ptr(),
                0,
                KEY_QUERY_VALUE | KEY_WOW64_64KEY,
                &mut hkey,
            )
        };
        if rc == ERROR_SUCCESS && !hkey.is_null() {
            Some(RegKey(hkey))
        } else {
            None
        }
    }

    pub(super) fn read_string(key: &RegKey, name: &str) -> Option<String> {
        let wide_name = to_wide_nul(name);
        let mut ty: u32 = 0;
        let mut buf = [0u16; 520];
        let mut byte_len = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegQueryValueExW(
                key.0,
                wide_name.as_ptr(),
                ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr().cast::<u8>(),
                &mut byte_len,
            )
        };
        if rc != ERROR_SUCCESS || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
            return None;
        }
        let words = (byte_len as usize) / 2;
        let slice = &buf[..words.min(buf.len())];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..end]))
    }

    pub(super) fn read_dword(key: &RegKey, name: &str) -> Option<u32> {
        let wide_name = to_wide_nul(name);
        let mut ty: u32 = 0;
        let mut val: u32 = 0;
        let mut byte_len: u32 = 4;
        let rc = unsafe {
            RegQueryValueExW(
                key.0,
                wide_name.as_ptr(),
                ptr::null_mut(),
                &mut ty,
                (&mut val as *mut u32).cast::<u8>(),
                &mut byte_len,
            )
        };
        if rc == ERROR_SUCCESS && ty == REG_DWORD && byte_len == 4 {
            Some(val)
        } else {
            None
        }
    }
}

#[cfg(windows)]
fn probe_usbip_driver() -> DriverStatus {
    use reg::{HKEY_LOCAL_MACHINE, open_readonly, read_dword, read_string};

    const SERVICE_DISABLED: u32 = 4;

    const USBIP_UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1";
    const USBIP_SERVICE_KEY: &str = r"SYSTEM\CurrentControlSet\Services\usbip2_ude";
    #[cfg(feature = "legacy-bridge")]
    const USBIP_SERVICE_ENUM_KEY: &str = r"SYSTEM\CurrentControlSet\Services\usbip2_ude\Enum";

    let mut status = DriverStatus::default();

    if let Some(key) = open_readonly(HKEY_LOCAL_MACHINE, USBIP_UNINSTALL_KEY) {
        status.installed = true;
        if let Some(raw_ver) = read_string(&key, "DisplayVersion") {
            status.version = sanitize_version(&raw_ver);
        }
    }

    if let Some(key) = open_readonly(HKEY_LOCAL_MACHINE, USBIP_SERVICE_KEY) {
        status.installed = true;
        if let Some(start) = read_dword(&key, "Start") {
            status.disabled = start == SERVICE_DISABLED;
        }
    }

    #[cfg(not(feature = "legacy-bridge"))]
    {
        status.interface_present = crate::windows_xbox::driver_available();
        status.installed |= status.interface_present;
    }
    #[cfg(feature = "legacy-bridge")]
    if let Some(key) = open_readonly(HKEY_LOCAL_MACHINE, USBIP_SERVICE_ENUM_KEY)
        && let Some(count) = read_dword(&key, "Count")
        && count > 0
    {
        status.installed = true;
        status.interface_present = true;
    }

    status
}

/// PadRelay Legacy's per-user uninstall entry, the one PadRelay Setup reads.
#[cfg(windows)]
const LEGACY_UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{9D3AF7D3-1AC5-4942-81B8-57FB06A5772C}_is1";

/// Whether PadRelay Legacy is installed for this user, found the way Setup
/// finds it: its uninstaller and `PadRelay.exe` beside it still exist.
#[cfg(windows)]
pub(crate) fn legacy_installed() -> bool {
    let Some(key) = reg::open_readonly(reg::HKEY_CURRENT_USER, LEGACY_UNINSTALL_KEY) else {
        return false;
    };
    reg::read_string(&key, "UninstallString")
        .and_then(|raw| legacy_uninstaller(&raw))
        .is_some_and(|unins| unins.is_file() && unins.with_file_name("PadRelay.exe").is_file())
}

/// The uninstaller in an `UninstallString`: `"C:\...\unins000.exe" /args`
/// or an unquoted path ending in `.exe`. Only an absolute local path.
pub(crate) fn legacy_uninstaller(raw: &str) -> Option<std::path::PathBuf> {
    let raw = raw.trim();
    let path = if let Some(rest) = raw.strip_prefix('"') {
        &rest[..rest.find('"')?]
    } else {
        let end = raw.to_ascii_lowercase().find(".exe")? + 4;
        &raw[..end]
    };
    let bytes = path.as_bytes();
    let local = bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] == b'\\'
        && !path.contains("..");
    let name = path.rsplit('\\').next()?.to_ascii_lowercase();
    let unins = name.len() == 12
        && name.starts_with("unins")
        && name.ends_with(".exe")
        && name.as_bytes()[5..8].iter().all(u8::is_ascii_digit);
    (local && unins).then(|| std::path::PathBuf::from(path))
}

pub(crate) fn evaluate_legacy(installed: bool) -> Option<Line> {
    installed.then(|| Line {
        title: crate::health::LEGACY_INSTALLED.to_string(),
        detail: "PadRelay Legacy can start at sign-in and compete with PadRelay for the controller. PadRelay Setup can remove it and keep your Legacy profiles and the usbip-win2 driver.".to_string(),
        state: State::Info,
    })
}

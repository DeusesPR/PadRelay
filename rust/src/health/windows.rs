//! Read-only Windows diagnostics for PadRelayBridge.dll and usbip-win2 driver presence.
//!
//! Never loads DLLs, opens devices, activates drivers, installs components, or
//! spawns external commands. All driver checks use read-only registry queries
//! (`KEY_QUERY_VALUE | KEY_WOW64_64KEY`).

use std::fs;
use std::path::Path;

use crate::health::{Line, State};

pub(crate) const BRIDGE_DLL_NAME: &str = "PadRelayBridge.dll";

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
            title: "Virtual controller driver missing".to_string(),
            detail: "The usbip-win2 driver isn't installed, so games won't see a virtual Xbox controller. Run PadRelay Setup to install it, then restart Windows if prompted.".to_string(),
            state: State::Warning,
        };
    }

    if status.disabled {
        return Line {
            title: "Virtual controller driver disabled".to_string(),
            detail: format!(
                "The usbip-win2 driver{ver_note} is installed, but its Windows service is disabled. Run PadRelay Setup to repair it, then restart Windows."
            ),
            state: State::Warning,
        };
    }

    let active_note = if status.interface_present {
        " and its virtual bus interface is active"
    } else {
        ""
    };
    Line {
        title: "Virtual controller driver ready".to_string(),
        detail: format!(
            "The usbip-win2 driver{ver_note} is installed{active_note}. Games can receive virtual Xbox controller input."
        ),
        state: State::Good,
    }
}

#[cfg(windows)]
pub(crate) fn scan_windows(exe_dir: Option<&Path>) -> Vec<Line> {
    let bridge = evaluate_bridge(inspect_bridge_in_dir(exe_dir));
    let driver = evaluate_driver(&probe_usbip_driver());
    vec![bridge, driver]
}

#[cfg(windows)]
fn probe_usbip_driver() -> DriverStatus {
    use std::ffi::c_void;
    use std::ptr;

    type Hkey = *mut c_void;

    const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002usize as Hkey;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_WOW64_64KEY: u32 = 0x0100;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    const REG_DWORD: u32 = 4;
    const ERROR_SUCCESS: i32 = 0;
    const SERVICE_DISABLED: u32 = 4;

    const USBIP_UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1";
    const USBIP_SERVICE_KEY: &str = r"SYSTEM\CurrentControlSet\Services\usbip2_ude";
    const USBIP_SERVICE_ENUM_KEY: &str = r"SYSTEM\CurrentControlSet\Services\usbip2_ude\Enum";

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

    struct RegKey(Hkey);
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

    fn open_hklm_readonly(sub_key: &str) -> Option<RegKey> {
        let wide = to_wide_nul(sub_key);
        let mut hkey: Hkey = ptr::null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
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

    fn read_reg_string(key: &RegKey, name: &str) -> Option<String> {
        let wide_name = to_wide_nul(name);
        let mut ty: u32 = 0;
        let mut buf = [0u16; 128];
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

    fn read_reg_dword(key: &RegKey, name: &str) -> Option<u32> {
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

    let mut status = DriverStatus::default();

    if let Some(key) = open_hklm_readonly(USBIP_UNINSTALL_KEY) {
        status.installed = true;
        if let Some(raw_ver) = read_reg_string(&key, "DisplayVersion") {
            status.version = sanitize_version(&raw_ver);
        }
    }

    if let Some(key) = open_hklm_readonly(USBIP_SERVICE_KEY) {
        status.installed = true;
        if let Some(start) = read_reg_dword(&key, "Start") {
            status.disabled = start == SERVICE_DISABLED;
        }
    }

    if let Some(key) = open_hklm_readonly(USBIP_SERVICE_ENUM_KEY)
        && let Some(count) = read_reg_dword(&key, "Count")
        && count > 0
    {
        status.installed = true;
        status.interface_present = true;
    }

    status
}

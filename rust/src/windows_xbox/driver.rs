//! Direct Win32 FFI for read-only `usbip-win2` driver discovery and local VHCI attach.
//!
//! Uses only `setupapi.dll` and `kernel32.dll` against an already-installed
//! `usbip-win2` driver. Never installs, modifies, or starts system drivers,
//! never writes the registry, and never spawns external executables.
//!
//! Upstream credits:
//! - SISR v0.6.2 and VIIPER v0.9.0: copyright 2025-2026 Peter Repukat (Alia5), GPL-3.0-or-later.
//! - PadRelay modifications: copyright 2026 PadRelay contributors, GPL-3.0-or-later.
//! - usbip-win2 driver (external prerequisite): copyright 2021-2026 Vadym Hrynchyshyn, BSD-2-Clause.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;
use std::sync::{Arc, Mutex};

use super::usbip::CancelToken;

type Handle = *mut c_void;
type Bool = i32;

const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

const DIGCF_PRESENT: u32 = 0x0000_0002;
const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_USER_BUFFER: u32 = 1784;

const FILE_DEVICE_UNKNOWN: u32 = 0x0000_0022;
const METHOD_BUFFERED: u32 = 0;
const FILE_READ_DATA: u32 = 0x0001;
const FILE_WRITE_DATA: u32 = 0x0002;

/// `IOCTL_USBIP_VHCI_PLUGIN_HARDWARE` for `usbip-win2`.
pub const IOCTL_PLUGIN_HARDWARE: u32 = (FILE_DEVICE_UNKNOWN << 16)
    | ((FILE_READ_DATA | FILE_WRITE_DATA) << 14)
    | (0x800 << 2)
    | METHOD_BUFFERED;

pub const BUS_ID_SIZE: usize = 32;
pub const NI_MAX_SERV: usize = 32;
pub const NI_MAX_HOST: usize = 1025;
pub const NI_MAX_SERIAL: usize = 16;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// Device interface GUID published by an already-installed `usbip-win2` VHCI driver.
const USBIP_WIN2_DEVICE_GUID: Guid = Guid {
    data1: 0xB403_0C06,
    data2: 0xDC5F,
    data3: 0x4FCC,
    data4: [0x87, 0xEB, 0xE5, 0x51, 0x5A, 0x09, 0x35, 0xC0],
};

#[repr(C)]
struct SpDeviceInterfaceData {
    cb_size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: usize,
}

#[cfg_attr(target_pointer_width = "32", repr(C, packed))]
#[cfg_attr(target_pointer_width = "64", repr(C))]
struct SpDeviceInterfaceDetailDataW {
    cb_size: u32,
    device_path: [u16; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeviceLocation {
    pub bus_id: [u8; BUS_ID_SIZE],
    pub service: [u8; NI_MAX_SERV],
    pub host: [u8; NI_MAX_HOST],
}

impl DeviceLocation {
    pub fn loopback(port: u16, bus_id_str: &str) -> Result<Self, String> {
        if port == 0 {
            return Err("invalid loopback TCP port 0".to_string());
        }
        let mut loc = Self {
            bus_id: [0u8; BUS_ID_SIZE],
            service: [0u8; NI_MAX_SERV],
            host: [0u8; NI_MAX_HOST],
        };
        let bus_bytes = bus_id_str.as_bytes();
        if bus_bytes.is_empty() || bus_bytes.len() >= loc.bus_id.len() {
            return Err(format!("invalid USB/IP bus ID: {bus_id_str}"));
        }
        loc.bus_id[..bus_bytes.len()].copy_from_slice(bus_bytes);

        let port_str = port.to_string();
        let port_bytes = port_str.as_bytes();
        if port_bytes.len() >= loc.service.len() {
            return Err(format!("invalid USB/IP service port: {port_str}"));
        }
        loc.service[..port_bytes.len()].copy_from_slice(port_bytes);

        let host = b"127.0.0.1";
        loc.host[..host.len()].copy_from_slice(host);
        Ok(loc)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ImportedDeviceLocationNoHash {
    pub port_output: i32,
    pub loc: DeviceLocation,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ImportedDeviceLocationWithHash {
    pub port_output: i32,
    pub location_hash: u32,
    pub loc: DeviceLocation,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Tail978 {
    pub serial: [u8; NI_MAX_SERIAL],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Tail980 {
    pub serial: [u8; NI_MAX_SERIAL],
    pub wsk_events: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AttachIoctl977 {
    pub size: u32,
    pub imported: ImportedDeviceLocationNoHash,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AttachIoctl978 {
    pub size: u32,
    pub imported: ImportedDeviceLocationNoHash,
    pub tail: Tail978,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AttachIoctl980 {
    pub size: u32,
    pub imported: ImportedDeviceLocationNoHash,
    pub tail: Tail980,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AttachIoctl981 {
    pub size: u32,
    pub imported: ImportedDeviceLocationWithHash,
    pub tail: Tail980,
}

#[link(name = "setupapi")]
unsafe extern "system" {
    fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        hwnd_parent: Handle,
        flags: u32,
    ) -> Handle;

    fn SetupDiEnumDeviceInterfaces(
        device_info_set: Handle,
        device_info_data: *const c_void,
        interface_class_guid: *const Guid,
        member_index: u32,
        device_interface_data: *mut SpDeviceInterfaceData,
    ) -> Bool;

    fn SetupDiGetDeviceInterfaceDetailW(
        device_info_set: Handle,
        device_interface_data: *const SpDeviceInterfaceData,
        device_interface_detail_data: *mut SpDeviceInterfaceDetailDataW,
        device_interface_detail_data_size: u32,
        required_size: *mut u32,
        device_info_data: *mut c_void,
    ) -> Bool;

    fn SetupDiDestroyDeviceInfoList(device_info_set: Handle) -> Bool;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;

    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *const c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: Handle,
    ) -> Handle;

    fn DeviceIoControl(
        device: Handle,
        io_control_code: u32,
        in_buffer: *const c_void,
        in_buffer_size: u32,
        out_buffer: *mut c_void,
        out_buffer_size: u32,
        bytes_returned: *mut u32,
        overlapped: *mut c_void,
    ) -> Bool;

    fn CancelIoEx(file: Handle, overlapped: *const c_void) -> Bool;

    fn CloseHandle(object: Handle) -> Bool;
}

struct DevInfoGuard(Handle);
impl Drop for DevInfoGuard {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }
}

/// Resolves the UTF-16 NUL-terminated device interface path for the active `usbip-win2` VHCI.
pub(super) fn query_vhci_interface_path() -> Result<Vec<u16>, String> {
    let dev_info = unsafe {
        SetupDiGetClassDevsW(
            &USBIP_WIN2_DEVICE_GUID,
            ptr::null(),
            ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if dev_info == INVALID_HANDLE_VALUE {
        let code = unsafe { GetLastError() };
        return Err(format!(
            "usbip-win2 driver discovery failed (Win32 error {code})"
        ));
    }
    let _guard = DevInfoGuard(dev_info);

    let mut iface: SpDeviceInterfaceData = unsafe { zeroed() };
    iface.cb_size = size_of::<SpDeviceInterfaceData>() as u32;
    let ok = unsafe {
        SetupDiEnumDeviceInterfaces(
            dev_info,
            ptr::null(),
            &USBIP_WIN2_DEVICE_GUID,
            0,
            &mut iface,
        )
    };
    if ok == 0 {
        return Err("Windows could not find the usbip-win2 driver. In PadRelay, open Settings → Fix a problem → Check everything and choose Install driver.".to_string());
    }

    let mut required_size = 0u32;
    let ok_size = unsafe {
        SetupDiGetDeviceInterfaceDetailW(
            dev_info,
            &iface,
            ptr::null_mut(),
            0,
            &mut required_size,
            ptr::null_mut(),
        )
    };
    let size_err = unsafe { GetLastError() };
    if ok_size == 0 && size_err != ERROR_INSUFFICIENT_BUFFER {
        return Err(format!(
            "SetupDiGetDeviceInterfaceDetailW size query failed (Win32 error {size_err})"
        ));
    }
    let min_size = size_of::<SpDeviceInterfaceDetailDataW>() as u32;
    if required_size < min_size || required_size > 65536 {
        return Err(format!(
            "invalid SetupDiGetDeviceInterfaceDetailW size {required_size}"
        ));
    }

    let u32_len = (required_size as usize).div_ceil(size_of::<u32>());
    let mut backing = vec![0u32; u32_len];
    let detail_ptr = backing.as_mut_ptr() as *mut SpDeviceInterfaceDetailDataW;
    unsafe {
        ptr::addr_of_mut!((*detail_ptr).cb_size).write_unaligned(min_size);
    }

    let ok_detail = unsafe {
        SetupDiGetDeviceInterfaceDetailW(
            dev_info,
            &iface,
            detail_ptr,
            required_size,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if ok_detail == 0 {
        let code = unsafe { GetLastError() };
        return Err(format!(
            "SetupDiGetDeviceInterfaceDetailW failed (Win32 error {code})"
        ));
    }

    let path_offset_bytes = size_of::<u32>();
    let path_u16_count = ((required_size as usize).saturating_sub(path_offset_bytes)) / 2;
    let path_ptr = unsafe { (detail_ptr as *const u8).add(path_offset_bytes) as *const u16 };
    let raw_slice = unsafe { std::slice::from_raw_parts(path_ptr, path_u16_count) };
    let nul_pos = raw_slice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(raw_slice.len());
    let mut path = raw_slice[..nul_pos].to_vec();
    path.push(0);
    Ok(path)
}

unsafe fn submit_plugin_ioctl(handle: Handle, buf: *mut u8, size: u32) -> Result<u32, u32> {
    let mut bytes_returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_PLUGIN_HARDWARE,
            buf as *const c_void,
            size,
            buf as *mut c_void,
            size,
            &mut bytes_returned,
            ptr::null_mut(),
        )
    };
    if ok != 0 {
        Ok(bytes_returned)
    } else {
        Err(unsafe { GetLastError() })
    }
}

/// Attaches the local loopback USB/IP endpoint to the already-installed `usbip-win2`
/// VHCI driver via `IOCTL_PLUGIN_HARDWARE`. Supports cancellation via `CancelIoEx`.
pub fn attach_vhci(port: u16, bus_id: &str, cancel: &Arc<CancelToken>) -> Result<i32, String> {
    if cancel.is_cancelled() {
        return Err("attach cancelled before opening usbip-win2 VHCI".to_string());
    }
    let loc = DeviceLocation::loopback(port, bus_id)?;
    let path = query_vhci_interface_path()?;

    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let code = unsafe { GetLastError() };
        return Err(format!(
            "failed to open usbip-win2 VHCI device (Win32 error {code})"
        ));
    }

    // Synchronize CancelIoEx with CloseHandle so a closed/reused handle is never cancelled.
    let shared_handle = Arc::new(Mutex::new(Some(handle as isize)));
    let cancel_handle = Arc::clone(&shared_handle);
    cancel.on_cancel(move || {
        let guard = cancel_handle.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(raw) = *guard {
            unsafe {
                let _ = CancelIoEx(raw as Handle, ptr::null());
            }
        }
    });

    let result = run_attach_ioctls(handle, loc, cancel);

    // Clear shared handle under lock before closing it.
    {
        let mut guard = shared_handle.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }
    unsafe {
        let _ = CloseHandle(handle);
    }

    result
}

fn run_attach_ioctls(
    handle: Handle,
    loc: DeviceLocation,
    cancel: &Arc<CancelToken>,
) -> Result<i32, String> {
    if cancel.is_cancelled() {
        return Err("attach cancelled".to_string());
    }

    // Try newest to oldest usbip-win2 IOCTL struct revisions on ERROR_INVALID_USER_BUFFER.
    let mut r981 = AttachIoctl981 {
        size: size_of::<AttachIoctl981>() as u32,
        imported: ImportedDeviceLocationWithHash {
            port_output: 0,
            location_hash: 0,
            loc,
        },
        tail: Tail980 {
            serial: [0u8; NI_MAX_SERIAL],
            wsk_events: 0,
        },
    };
    let last_err = match unsafe {
        submit_plugin_ioctl(handle, (&mut r981 as *mut AttachIoctl981).cast(), r981.size)
    } {
        Ok(_) => return validate_vhci_port(r981.imported.port_output),
        Err(code) if code != ERROR_INVALID_USER_BUFFER => code,
        Err(_) => {
            if cancel.is_cancelled() {
                return Err("attach cancelled".to_string());
            }
            let mut r980 = AttachIoctl980 {
                size: size_of::<AttachIoctl980>() as u32,
                imported: ImportedDeviceLocationNoHash {
                    port_output: 0,
                    loc,
                },
                tail: Tail980 {
                    serial: [0u8; NI_MAX_SERIAL],
                    wsk_events: 0,
                },
            };
            match unsafe {
                submit_plugin_ioctl(handle, (&mut r980 as *mut AttachIoctl980).cast(), r980.size)
            } {
                Ok(_) => return validate_vhci_port(r980.imported.port_output),
                Err(code) if code != ERROR_INVALID_USER_BUFFER => code,
                Err(_) => {
                    if cancel.is_cancelled() {
                        return Err("attach cancelled".to_string());
                    }
                    let mut r978 = AttachIoctl978 {
                        size: size_of::<AttachIoctl978>() as u32,
                        imported: ImportedDeviceLocationNoHash {
                            port_output: 0,
                            loc,
                        },
                        tail: Tail978 {
                            serial: [0u8; NI_MAX_SERIAL],
                        },
                    };
                    match unsafe {
                        submit_plugin_ioctl(
                            handle,
                            (&mut r978 as *mut AttachIoctl978).cast(),
                            r978.size,
                        )
                    } {
                        Ok(_) => return validate_vhci_port(r978.imported.port_output),
                        Err(code) if code != ERROR_INVALID_USER_BUFFER => code,
                        Err(_) => {
                            if cancel.is_cancelled() {
                                return Err("attach cancelled".to_string());
                            }
                            let mut r977 = AttachIoctl977 {
                                size: size_of::<AttachIoctl977>() as u32,
                                imported: ImportedDeviceLocationNoHash {
                                    port_output: 0,
                                    loc,
                                },
                            };
                            match unsafe {
                                submit_plugin_ioctl(
                                    handle,
                                    (&mut r977 as *mut AttachIoctl977).cast(),
                                    r977.size,
                                )
                            } {
                                Ok(_) => return validate_vhci_port(r977.imported.port_output),
                                Err(code) => code,
                            }
                        }
                    }
                }
            }
        }
    };

    if cancel.is_cancelled() {
        return Err("attach cancelled".to_string());
    }
    Err(format!(
        "usbip-win2 IOCTL_PLUGIN_HARDWARE failed (Win32 error {last_err})"
    ))
}

fn validate_vhci_port(port_output: i32) -> Result<i32, String> {
    if port_output <= 0 {
        return Err(format!(
            "usbip-win2 returned invalid virtual USB port {port_output}"
        ));
    }
    Ok(port_output)
}

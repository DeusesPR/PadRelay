//! Administrator installation, update, status inspection, and removal of
//! the optional `PadRelaySignIn` Windows service.
use super::runtime::{has_reparse_point, trusted_service_dir, verify_regular_non_reparse_file};
use super::{SERVICE_DISPLAY_NAME, SERVICE_NAME, Status};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs,
    io::Read,
    mem::size_of,
    path::{Path, PathBuf},
    ptr,
    thread::sleep,
    time::{Duration, Instant},
};

const SC_MANAGER_CONNECT: u32 = 0x0001;
const SC_MANAGER_ALL_ACCESS: u32 = 0x000F_003F;

const SERVICE_QUERY_CONFIG: u32 = 0x0001;
const SERVICE_QUERY_STATUS: u32 = 0x0004;
const SERVICE_STOP: u32 = 0x0020;
const DELETE: u32 = 0x0001_0000;
const SERVICE_ALL_ACCESS: u32 = 0x000F_01FF;

const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
const SERVICE_AUTO_START: u32 = 0x0000_0002;
const SERVICE_ERROR_NORMAL: u32 = 0x0000_0001;

const SERVICE_STOPPED: u32 = 0x0000_0001;
const SERVICE_RUNNING: u32 = 0x0000_0004;
const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;

const SC_STATUS_PROCESS_INFO: u32 = 0;
const SERVICE_CONFIG_DESCRIPTION: u32 = 1;
const SERVICE_CONFIG_FAILURE_ACTIONS: u32 = 2;
const SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO: u32 = 6;
const SC_ACTION_RESTART: u32 = 1;

const ERROR_SERVICE_ALREADY_RUNNING: i32 = 1056;
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
const ERROR_CANCELLED: i32 = 1223;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_ELEVATION_CLASS: u32 = 20;
const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
const SEE_MASK_NOASYNC: u32 = 0x0000_0100;
const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 0x0000_0004;
const WAIT_TIMEOUT: u32 = 258;
const INFINITE: u32 = 0xFFFF_FFFF;

type ScHandle = *mut c_void;
type Handle = *mut c_void;

#[repr(C)]
struct ServiceStatus {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    check_point: u32,
    wait_hint: u32,
}

#[repr(C)]
struct ServiceStatusProcess {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    check_point: u32,
    wait_hint: u32,
    process_id: u32,
    service_flags: u32,
}

#[repr(C)]
struct QueryServiceConfigW {
    service_type: u32,
    start_type: u32,
    error_control: u32,
    binary_path_name: *mut u16,
    load_order_group: *mut u16,
    tag_id: u32,
    dependencies: *mut u16,
    service_start_name: *mut u16,
    display_name: *mut u16,
}

#[repr(C)]
struct ServiceDescriptionW {
    description: *mut u16,
}

#[repr(C)]
struct ServiceRequiredPrivilegesInfoW {
    required_privileges: *mut u16,
}

#[repr(C)]
struct ScAction {
    action_type: u32,
    delay: u32,
}

#[repr(C)]
struct ServiceFailureActionsW {
    reset_period: u32,
    reboot_msg: *mut u16,
    command: *mut u16,
    num_actions: u32,
    actions: *mut ScAction,
}

#[repr(C)]
struct ShellExecuteInfoW {
    cb_size: u32,
    mask: u32,
    hwnd: *mut c_void,
    verb: *const u16,
    file: *const u16,
    parameters: *const u16,
    directory: *const u16,
    show: i32,
    inst_app: *mut c_void,
    id_list: *mut c_void,
    class: *const u16,
    key_class: *mut c_void,
    hot_key: u32,
    icon_or_monitor: *mut c_void,
    process: Handle,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenSCManagerW(machine: *const u16, database: *const u16, access: u32) -> ScHandle;
    fn OpenServiceW(manager: ScHandle, name: *const u16, access: u32) -> ScHandle;
    fn CreateServiceW(
        manager: ScHandle,
        service_name: *const u16,
        display_name: *const u16,
        access: u32,
        service_type: u32,
        start_type: u32,
        error_control: u32,
        binary_path: *const u16,
        load_order_group: *const u16,
        tag_id: *mut u32,
        dependencies: *const u16,
        start_name: *const u16,
        password: *const u16,
    ) -> ScHandle;
    fn ChangeServiceConfigW(
        service: ScHandle,
        service_type: u32,
        start_type: u32,
        error_control: u32,
        binary_path: *const u16,
        load_order_group: *const u16,
        tag_id: *mut u32,
        dependencies: *const u16,
        start_name: *const u16,
        password: *const u16,
        display_name: *const u16,
    ) -> i32;
    fn ChangeServiceConfig2W(service: ScHandle, info_level: u32, info: *const c_void) -> i32;
    fn QueryServiceStatusEx(
        service: ScHandle,
        info_level: u32,
        buf: *mut u8,
        buf_size: u32,
        needed: *mut u32,
    ) -> i32;
    fn QueryServiceConfigW(
        service: ScHandle,
        config: *mut u8,
        buf_size: u32,
        needed: *mut u32,
    ) -> i32;
    fn StartServiceW(service: ScHandle, argc: u32, argv: *const *const u16) -> i32;
    fn ControlService(service: ScHandle, control: u32, status: *mut ServiceStatus) -> i32;
    fn DeleteService(service: ScHandle) -> i32;
    fn CloseServiceHandle(obj: ScHandle) -> i32;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        info_class: u32,
        info: *mut c_void,
        len: u32,
        needed: *mut u32,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> isize;
    fn CloseHandle(h: Handle) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(process: Handle, exit_code: *mut u32) -> i32;
    fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteExW(exec_info: *mut ShellExecuteInfoW) -> i32;
}

struct ScGuard(ScHandle);
impl Drop for ScGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: valid SCM or service handle.
            unsafe {
                CloseServiceHandle(self.0);
            }
        }
    }
}

struct WinHandle(Handle);
impl Drop for WinHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: valid Win32 handle.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn wide_str(ptr_w: *const u16) -> String {
    if ptr_w.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while *ptr_w.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr_w, len))
    }
}

fn driver_ready() -> bool {
    #[cfg(not(feature = "legacy-bridge"))]
    {
        crate::windows_xbox::driver_available()
    }
    #[cfg(feature = "legacy-bridge")]
    {
        true
    }
}

pub(crate) fn format_service_command(cli_exe: &Path) -> Result<String, String> {
    let raw = cli_exe
        .to_str()
        .ok_or_else(|| "Service path is not valid UTF-8.".to_string())?;
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c == '\0' || c == '\r' || c == '\n' || c == '"')
    {
        return Err("Service path contains invalid characters.".into());
    }
    Ok(format!("\"{trimmed}\" --sign-in-service"))
}

pub(crate) fn service_command_matches(configured: &str, expected_exe: &Path) -> bool {
    let Ok(expected) = format_service_command(expected_exe) else {
        return false;
    };
    configured.trim().eq_ignore_ascii_case(&expected)
}

fn file_digest(path: &Path) -> Result<[u8; 32], String> {
    verify_regular_non_reparse_file(path)?;
    let mut file =
        fs::File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

fn validate_pe_header(path: &Path) -> Result<(), String> {
    verify_regular_non_reparse_file(path)?;
    let mut header = [0u8; 2];
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    file.read_exact(&mut header)
        .map_err(|_| format!("Invalid binary file: {}", path.display()))?;
    if &header != b"MZ" {
        return Err(format!("Expected a Windows binary at {}", path.display()));
    }
    Ok(())
}

fn current_source_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Could not resolve PadRelay directory.".into())
}

fn service_files_match(source_dir: &Path, service_dir: &Path) -> bool {
    let dst_cli = service_dir.join("PadRelay-Next-CLI.exe");
    let dst_sdl = service_dir.join("SDL3.dll");
    if verify_regular_non_reparse_file(&dst_cli).is_err()
        || verify_regular_non_reparse_file(&dst_sdl).is_err()
    {
        return false;
    }
    let src_cli = source_dir.join("PadRelay-Next-CLI.exe");
    let src_sdl = source_dir.join("SDL3.dll");
    if !src_cli.exists() || !src_sdl.exists() {
        return true;
    }
    match (
        file_digest(&src_cli),
        file_digest(&dst_cli),
        file_digest(&src_sdl),
        file_digest(&dst_sdl),
    ) {
        (Ok(a), Ok(b), Ok(c), Ok(d)) => a == b && c == d,
        _ => false,
    }
}

pub(crate) fn status() -> Status {
    let service_w = wide(SERVICE_NAME);
    // SAFETY: read-only SCM + service handle checks.
    let scm = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if scm.is_null() {
        return if driver_ready() {
            Status::Disabled
        } else {
            Status::DriverMissing
        };
    }
    let _scm_guard = ScGuard(scm);

    let svc = unsafe {
        OpenServiceW(
            scm,
            service_w.as_ptr(),
            SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG,
        )
    };
    if svc.is_null() {
        let code = std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or_default();
        let _ = ERROR_SERVICE_DOES_NOT_EXIST;
        let _ = code;
        return if driver_ready() {
            Status::Disabled
        } else {
            Status::DriverMissing
        };
    }
    let _svc_guard = ScGuard(svc);

    let mut ssp = ServiceStatusProcess {
        service_type: 0,
        current_state: 0,
        controls_accepted: 0,
        win32_exit_code: 0,
        service_specific_exit_code: 0,
        check_point: 0,
        wait_hint: 0,
        process_id: 0,
        service_flags: 0,
    };
    let mut needed = 0u32;
    let status_ok = unsafe {
        QueryServiceStatusEx(
            svc,
            SC_STATUS_PROCESS_INFO,
            (&mut ssp as *mut ServiceStatusProcess).cast::<u8>(),
            size_of::<ServiceStatusProcess>() as u32,
            &mut needed,
        )
    } != 0;

    let mut cfg_needed = 0u32;
    unsafe {
        QueryServiceConfigW(svc, ptr::null_mut(), 0, &mut cfg_needed);
    }
    let binary_matches = if cfg_needed >= size_of::<QueryServiceConfigW>() as u32 {
        let mut buf = vec![0u8; cfg_needed as usize];
        let ok =
            unsafe { QueryServiceConfigW(svc, buf.as_mut_ptr(), cfg_needed, &mut cfg_needed) } != 0;
        if ok {
            let cfg = unsafe { &*(buf.as_ptr().cast::<QueryServiceConfigW>()) };
            let configured_cmd = wide_str(cfg.binary_path_name);
            trusted_service_dir().ok().is_some_and(|dir| {
                service_command_matches(&configured_cmd, &dir.join("PadRelay-Next-CLI.exe"))
            })
        } else {
            false
        }
    } else {
        false
    };

    let files_ok = match (current_source_dir(), trusted_service_dir()) {
        (Ok(src), Ok(dst)) => service_files_match(&src, &dst),
        _ => false,
    };

    if !binary_matches || !files_ok {
        return Status::NeedsUpdate;
    }
    if status_ok && ssp.current_state == SERVICE_RUNNING {
        Status::Enabled
    } else {
        Status::Stopped
    }
}

pub(crate) fn is_elevated() -> bool {
    let mut token: Handle = ptr::null_mut();
    // SAFETY: current process pseudo-handle does not require closing; token handle closed by WinHandle.
    if unsafe { OpenProcessToken(GetCurrentProcess() as Handle, TOKEN_QUERY, &mut token) } == 0
        || token.is_null()
    {
        return false;
    }
    let _guard = WinHandle(token);
    let mut elevated: u32 = 0;
    let mut returned: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut elevated as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
            &mut returned,
        )
    };
    ok != 0 && elevated != 0
}

fn run_elevated_cli(action: &str) -> Result<Status, String> {
    let dir = current_source_dir()?;
    let cli = dir.join("PadRelay-Next-CLI.exe");
    verify_regular_non_reparse_file(&cli)?;
    let cli_str = cli.to_string_lossy();
    let clean_cli = cli_str.strip_prefix(r"\\?\").unwrap_or(&cli_str);
    let verb = wide("runas");
    let file = wide(clean_cli);
    let params = wide(&format!("sign-in {action}"));
    let mut sei = ShellExecuteInfoW {
        cb_size: size_of::<ShellExecuteInfoW>() as u32,
        mask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd: ptr::null_mut(),
        verb: verb.as_ptr(),
        file: file.as_ptr(),
        parameters: params.as_ptr(),
        directory: ptr::null(),
        show: 0,
        inst_app: ptr::null_mut(),
        id_list: ptr::null_mut(),
        class: ptr::null(),
        key_class: ptr::null_mut(),
        hot_key: 0,
        icon_or_monitor: ptr::null_mut(),
        process: ptr::null_mut(),
    };
    // SAFETY: ShellExecuteExW elevates sibling PadRelay-Next-CLI.exe with fixed args.
    if unsafe { ShellExecuteExW(&mut sei) } == 0 {
        let code = std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or_default();
        if code == ERROR_CANCELLED {
            return Err(
                "Windows administrator permission was canceled. No changes were made.".into(),
            );
        }
        return Err(format!(
            "Could not ask for administrator permission (error {code})."
        ));
    }
    if sei.process.is_null() {
        return Err("Administrator setup process did not start.".into());
    }
    let proc_guard = WinHandle(sei.process);
    // SAFETY: valid process handle returned with SEE_MASK_NOCLOSEPROCESS.
    unsafe {
        WaitForSingleObject(proc_guard.0, INFINITE);
    }
    let mut code = 1u32;
    unsafe {
        GetExitCodeProcess(proc_guard.0, &mut code);
    }
    if code != 0 {
        return Err(format!(
            "Updating the sign-in service failed (exit code {code})."
        ));
    }
    Ok(status())
}

fn ensure_safe_directory(path: &Path) -> Result<(), String> {
    if path.exists() {
        if has_reparse_point(path).map_err(|e| e.to_string())? {
            return Err(format!(
                "Refusing symlink or junction at {}",
                path.display()
            ));
        }
    } else {
        fs::create_dir_all(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn copy_verified(src: &Path, dst: &Path) -> Result<(), String> {
    validate_pe_header(src)?;
    if dst.exists() && has_reparse_point(dst).map_err(|e| e.to_string())? {
        return Err(format!("Refusing symlink or junction at {}", dst.display()));
    }
    if dst.is_file() && file_digest(src).ok() == file_digest(dst).ok() {
        return Ok(());
    }
    let tmp = dst.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    fs::copy(src, &tmp).map_err(|e| format!("Failed to stage {}: {e}", dst.display()))?;
    if let Err(err) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Failed to install {}: {err}", dst.display()));
    }
    Ok(())
}

fn stop_and_wait(svc: ScHandle, timeout: Duration) -> Result<(), String> {
    let mut st = ServiceStatus {
        service_type: 0,
        current_state: 0,
        controls_accepted: 0,
        win32_exit_code: 0,
        service_specific_exit_code: 0,
        check_point: 0,
        wait_hint: 0,
    };
    let mut ssp = ServiceStatusProcess {
        service_type: 0,
        current_state: 0,
        controls_accepted: 0,
        win32_exit_code: 0,
        service_specific_exit_code: 0,
        check_point: 0,
        wait_hint: 0,
        process_id: 0,
        service_flags: 0,
    };
    let mut needed = 0u32;
    if unsafe {
        QueryServiceStatusEx(
            svc,
            SC_STATUS_PROCESS_INFO,
            (&mut ssp as *mut ServiceStatusProcess).cast::<u8>(),
            size_of::<ServiceStatusProcess>() as u32,
            &mut needed,
        )
    } != 0
        && ssp.current_state == SERVICE_STOPPED
    {
        return Ok(());
    }
    unsafe {
        ControlService(svc, SERVICE_CONTROL_STOP, &mut st);
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if unsafe {
            QueryServiceStatusEx(
                svc,
                SC_STATUS_PROCESS_INFO,
                (&mut ssp as *mut ServiceStatusProcess).cast::<u8>(),
                size_of::<ServiceStatusProcess>() as u32,
                &mut needed,
            )
        } != 0
            && ssp.current_state == SERVICE_STOPPED
        {
            return Ok(());
        }
        sleep(Duration::from_millis(100));
    }
    Err("Timed out waiting for the existing sign-in service to stop.".into())
}

pub(crate) fn enable() -> Result<Status, String> {
    if !driver_ready() {
        return Err(
            "Install the usbip-win2 driver first before enabling Windows sign-in controller support."
                .into(),
        );
    }
    let src_dir = current_source_dir()?;
    let src_cli = src_dir.join("PadRelay-Next-CLI.exe");
    let src_sdl = src_dir.join("SDL3.dll");
    validate_pe_header(&src_cli)?;
    validate_pe_header(&src_sdl)?;

    if !is_elevated() {
        return run_elevated_cli("enable");
    }

    let trusted = trusted_service_dir()?;
    let root = trusted
        .parent()
        .ok_or_else(|| "Invalid Program Files directory.".to_string())?;
    ensure_safe_directory(root)?;
    ensure_safe_directory(&trusted)?;

    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_ALL_ACCESS) };
    if manager.is_null() {
        return Err("Failed to open Windows Service Control Manager.".into());
    }
    let manager_guard = ScGuard(manager);

    let service_w = wide(SERVICE_NAME);
    let existing = unsafe { OpenServiceW(manager_guard.0, service_w.as_ptr(), SERVICE_ALL_ACCESS) };
    let existing_guard = (!existing.is_null()).then_some(ScGuard(existing));
    if let Some(svc) = &existing_guard {
        stop_and_wait(svc.0, Duration::from_secs(10))?;
    }

    let dst_cli = trusted.join("PadRelay-Next-CLI.exe");
    let dst_sdl = trusted.join("SDL3.dll");
    copy_verified(&src_cli, &dst_cli)?;
    copy_verified(&src_sdl, &dst_sdl)?;
    let notices = src_dir.join("THIRD-PARTY-NOTICES.txt");
    if notices.is_file() && !has_reparse_point(&notices).unwrap_or(true) {
        let _ = fs::copy(&notices, trusted.join("THIRD-PARTY-NOTICES.txt"));
    }

    let cmd_str = format_service_command(&dst_cli)?;
    let cmd_w = wide(&cmd_str);
    let display_w = wide(SERVICE_DISPLAY_NAME);

    let svc_guard = if let Some(svc) = existing_guard {
        let ok = unsafe {
            ChangeServiceConfigW(
                svc.0,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                cmd_w.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                display_w.as_ptr(),
            )
        };
        if ok == 0 {
            return Err("Failed to update sign-in service configuration.".into());
        }
        svc
    } else {
        let created = unsafe {
            CreateServiceW(
                manager_guard.0,
                service_w.as_ptr(),
                display_w.as_ptr(),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                cmd_w.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
            )
        };
        if created.is_null() {
            return Err("Failed to register the Windows sign-in service.".into());
        }
        ScGuard(created)
    };

    let mut desc_w = wide(
        "Provides stock Xbox 360 controller input for PadRelay on Windows sign-in and lock screens.",
    );
    let desc = ServiceDescriptionW {
        description: desc_w.as_mut_ptr(),
    };
    unsafe {
        ChangeServiceConfig2W(
            svc_guard.0,
            SERVICE_CONFIG_DESCRIPTION,
            (&desc as *const ServiceDescriptionW).cast::<c_void>(),
        );
    }

    // Keep only traverse check and Global\ object creation privileges.
    let mut privs_w: Vec<u16> = "SeChangeNotifyPrivilege\0SeCreateGlobalPrivilege\0\0"
        .encode_utf16()
        .collect();
    let privs = ServiceRequiredPrivilegesInfoW {
        required_privileges: privs_w.as_mut_ptr(),
    };
    unsafe {
        ChangeServiceConfig2W(
            svc_guard.0,
            SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
            (&privs as *const ServiceRequiredPrivilegesInfoW).cast::<c_void>(),
        );
    }

    let mut actions = [
        ScAction {
            action_type: SC_ACTION_RESTART,
            delay: 5000,
        },
        ScAction {
            action_type: SC_ACTION_RESTART,
            delay: 15000,
        },
    ];
    let failure = ServiceFailureActionsW {
        reset_period: 86_400,
        reboot_msg: ptr::null_mut(),
        command: ptr::null_mut(),
        num_actions: actions.len() as u32,
        actions: actions.as_mut_ptr(),
    };
    unsafe {
        ChangeServiceConfig2W(
            svc_guard.0,
            SERVICE_CONFIG_FAILURE_ACTIONS,
            (&failure as *const ServiceFailureActionsW).cast::<c_void>(),
        );
    }

    if unsafe { StartServiceW(svc_guard.0, 0, ptr::null()) } == 0 {
        let code = std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or_default();
        if code != ERROR_SERVICE_ALREADY_RUNNING {
            return Err("Registered sign-in service, but Windows could not start it.".into());
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if status() == Status::Enabled {
            return Ok(Status::Enabled);
        }
        sleep(Duration::from_millis(100));
    }
    Ok(status())
}

fn remove_file_or_schedule_reboot(path: &Path) {
    if !path.exists() {
        return;
    }
    if fs::remove_file(path).is_err() {
        let w = wide(&path.to_string_lossy());
        // SAFETY: fallback if disabling from inside the Program Files service copy itself.
        unsafe {
            MoveFileExW(w.as_ptr(), ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
        }
    }
}

pub(crate) fn disable() -> Result<Status, String> {
    if !is_elevated() {
        return run_elevated_cli("disable");
    }
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if !manager.is_null() {
        let manager_guard = ScGuard(manager);
        let service_w = wide(SERVICE_NAME);
        let svc = unsafe {
            OpenServiceW(
                manager_guard.0,
                service_w.as_ptr(),
                SERVICE_STOP | SERVICE_QUERY_STATUS | DELETE,
            )
        };
        if !svc.is_null() {
            let svc_guard = ScGuard(svc);
            let _ = stop_and_wait(svc_guard.0, Duration::from_secs(10));
            let _ = unsafe { DeleteService(svc_guard.0) };
        }
    }

    if let Ok(trusted) = trusted_service_dir() {
        for name in [
            "PadRelay-Next-CLI.exe",
            "SDL3.dll",
            "THIRD-PARTY-NOTICES.txt",
        ] {
            remove_file_or_schedule_reboot(&trusted.join(name));
        }
        let _ = fs::remove_dir(&trusted);
        if let Some(root) = trusted.parent() {
            let _ = fs::remove_dir(root);
        }
    }
    let _ = WAIT_TIMEOUT;
    Ok(status())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_command_quoting_and_pe_checks() {
        let cli = Path::new(r"\\?\C:\Program Files\PadRelay-Next\service\PadRelay-Next-CLI.exe");
        let cmd = format_service_command(cli).unwrap();
        assert_eq!(
            cmd,
            r#""C:\Program Files\PadRelay-Next\service\PadRelay-Next-CLI.exe" --sign-in-service"#
        );
        assert!(service_command_matches(&cmd.to_ascii_lowercase(), cli));
        assert!(!service_command_matches(
            r#""C:\Users\alice\AppData\Local\PadRelay-Next\PadRelay-Next-CLI.exe" --sign-in-service"#,
            cli
        ));

        let temp = tempfile::tempdir().unwrap();
        let bad = temp.path().join("not-pe.exe");
        fs::write(&bad, b"NOT_AN_EXE").unwrap();
        assert!(validate_pe_header(&bad).is_err());

        let good = temp.path().join("pe.exe");
        fs::write(&good, b"MZ\x90\x00").unwrap();
        assert!(validate_pe_header(&good).is_ok());
    }
}

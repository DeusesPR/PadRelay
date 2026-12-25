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

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;
const ERROR_SERVICE_ALREADY_RUNNING: i32 = 1056;
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
const ERROR_SERVICE_NOT_ACTIVE: i32 = 1062;
const ERROR_CANCELLED: i32 = 1223;
const SYNCHRONIZE: u32 = 0x0010_0000;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_ELEVATION_CLASS: u32 = 20;
const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
const SEE_MASK_NOASYNC: u32 = 0x0000_0100;
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 0x0000_0004;
const INFINITE: u32 = 0xFFFF_FFFF;

const SERVICE_START_PENDING: u32 = 0x0000_0002;
const SERVICE_STOP_PENDING: u32 = 0x0000_0003;

const EXIT_MAGIC: u32 = 0x5000_0000;
const EXIT_MAGIC_MASK: u32 = 0xFF00_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Step {
    DriverMissing = 1,
    InvalidSource = 2,
    UnsafePath = 3,
    OpenScm = 4,
    StopService = 5,
    CopyCli = 6,
    CopySdl = 7,
    ConfigureService = 8,
    StartService = 9,
    NotRunning = 10,
    DeleteService = 11,
    VerifyFiles = 12,
}

impl Step {
    fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::DriverMissing),
            2 => Some(Self::InvalidSource),
            3 => Some(Self::UnsafePath),
            4 => Some(Self::OpenScm),
            5 => Some(Self::StopService),
            6 => Some(Self::CopyCli),
            7 => Some(Self::CopySdl),
            8 => Some(Self::ConfigureService),
            9 => Some(Self::StartService),
            10 => Some(Self::NotRunning),
            11 => Some(Self::DeleteService),
            12 => Some(Self::VerifyFiles),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::DriverMissing => "usbip-win2 driver is not available",
            Self::InvalidSource => "PadRelay files beside the app are missing or invalid",
            Self::UnsafePath => "the service folder is not safe to write",
            Self::OpenScm => "could not open Windows Services",
            Self::StopService => "could not stop the existing sign-in service",
            Self::CopyCli => "could not replace PadRelay-Next-CLI.exe in Program Files",
            Self::CopySdl => "could not replace SDL3.dll in Program Files",
            Self::ConfigureService => "could not update the sign-in service configuration",
            Self::StartService => "Windows could not start the sign-in service",
            Self::NotRunning => "the sign-in service stopped or did not finish starting",
            Self::DeleteService => "could not remove the sign-in service",
            Self::VerifyFiles => "installed service files do not match this PadRelay copy",
        }
    }
}

#[derive(Debug)]
struct ManageError {
    step: Step,
    win32: u32,
    message: String,
}

impl ManageError {
    fn new(step: Step, win32: u32, message: impl Into<String>) -> Self {
        Self {
            step,
            win32,
            message: message.into(),
        }
    }

    fn exit_code(&self) -> i32 {
        (EXIT_MAGIC | ((self.step as u32) << 16) | (self.win32 & 0xFFFF)) as i32
    }
}

fn win32_hint(win32: u32) -> &'static str {
    match win32 {
        5 => " Access denied.",
        32 | 33 => " File is in use by another process. Restart Windows and try again.",
        1053 => " The service did not respond in time.",
        1058 => " The service is disabled in Windows Services.",
        1072 => {
            " The service is marked for deletion. Close Services or restart Windows, then try again."
        }
        _ => "",
    }
}

pub(crate) fn decode_exit_code(action: &str, code: u32) -> String {
    let verb = if action == "disable" {
        "Disabling"
    } else {
        "Updating"
    };
    if (code & EXIT_MAGIC_MASK) == EXIT_MAGIC {
        let step_byte = ((code >> 16) & 0xFF) as u8;
        let win32 = code & 0xFFFF;
        if let Some(step) = Step::from_code(step_byte) {
            let detail = if win32 != 0 {
                format!(" (error {win32}).{}", win32_hint(win32))
            } else {
                ".".to_string()
            };
            return format!(
                "{verb} the sign-in service failed: {}{detail}",
                step.label()
            );
        }
    }
    format!("{verb} the sign-in service failed (exit code {code}).")
}

fn last_win32() -> u32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or_default() as u32
}

fn err_win32(err: &std::io::Error) -> u32 {
    err.raw_os_error().unwrap_or_default() as u32
}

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
    fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> Handle;
    fn CloseHandle(h: Handle) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(process: Handle, exit_code: *mut u32) -> i32;
    fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteExW(exec_info: *mut ShellExecuteInfoW) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, co_init: u32) -> i32;
    fn CoUninitialize();
}

#[link(name = "user32")]
unsafe extern "system" {
    fn IsWindow(window: isize) -> i32;
    fn IsWindowVisible(window: isize) -> i32;
    fn IsIconic(window: isize) -> i32;
}

pub(crate) struct ComGuard(bool);
impl ComGuard {
    pub(crate) fn init_sta() -> Self {
        // SAFETY: paired with CoUninitialize only when CoInitializeEx succeeds (>= 0).
        let hr = unsafe {
            CoInitializeEx(
                ptr::null_mut(),
                COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };
        Self(hr >= 0)
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: CoInitializeEx succeeded on this thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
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

pub(crate) fn validate_pe_header(path: &Path) -> Result<(), String> {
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
    elevation() == Some(true)
}

pub(crate) fn elevation() -> Option<bool> {
    let mut token: Handle = ptr::null_mut();
    // SAFETY: current process pseudo-handle does not require closing; token handle closed by WinHandle.
    if unsafe { OpenProcessToken(GetCurrentProcess() as Handle, TOKEN_QUERY, &mut token) } == 0
        || token.is_null()
    {
        return None;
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
    (ok != 0).then_some(elevated != 0)
}

pub(crate) fn elevated_cli(command: &'static str, owner_hwnd: isize) -> Result<u32, String> {
    let dir = current_source_dir()?;
    let cli = dir.join("PadRelay-Next-CLI.exe");
    verify_regular_non_reparse_file(&cli)?;
    let dir_str = dir.to_string_lossy();
    let clean_dir = dir_str.strip_prefix(r"\\?\").unwrap_or(&dir_str);
    let cli_str = cli.to_string_lossy();
    let clean_cli = cli_str.strip_prefix(r"\\?\").unwrap_or(&cli_str);
    let _com = ComGuard::init_sta();
    let hwnd = if owner_hwnd != 0
        && unsafe {
            IsWindow(owner_hwnd) != 0
                && IsWindowVisible(owner_hwnd) != 0
                && IsIconic(owner_hwnd) == 0
        } {
        owner_hwnd as *mut c_void
    } else {
        ptr::null_mut()
    };
    let verb = wide("runas");
    let file = wide(clean_cli);
    let params = wide(command);
    let work_dir = wide(clean_dir);
    let mut sei = ShellExecuteInfoW {
        cb_size: size_of::<ShellExecuteInfoW>() as u32,
        mask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd,
        verb: verb.as_ptr(),
        file: file.as_ptr(),
        parameters: params.as_ptr(),
        directory: work_dir.as_ptr(),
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
    let mut code = 1u32;
    if unsafe { WaitForSingleObject(proc_guard.0, INFINITE) } != 0
        || unsafe { GetExitCodeProcess(proc_guard.0, &mut code) } == 0
    {
        return Err(format!(
            "Could not read the administrator setup result (error {}).",
            last_win32()
        ));
    }
    Ok(code)
}

fn run_elevated_cli(action: &str, owner_hwnd: isize) -> Result<Status, String> {
    let command = match action {
        "enable" => "sign-in enable",
        "disable" => "sign-in disable",
        _ => return Err("Unknown sign-in action.".into()),
    };
    let code = elevated_cli(command, owner_hwnd)?;
    if code != 0 {
        return Err(decode_exit_code(action, code));
    }
    let next = status();
    if action == "enable" && next != Status::Enabled {
        let msg = match next {
            Status::NeedsUpdate => {
                "Updating the sign-in service finished, but the installed service files still do not match this PadRelay copy."
            }
            Status::Stopped => {
                "The sign-in service was updated, but Windows left it stopped. Try Start service or check Windows Services."
            }
            Status::DriverMissing => {
                "The usbip-win2 driver is not available. Install the driver before enabling sign-in support."
            }
            _ => "The sign-in service did not stay enabled after updating.",
        };
        return Err(msg.into());
    }
    if action == "disable" && next.is_installed() {
        return Err(
            "Windows still reports the sign-in service as installed. Close Services or restart Windows, then try again."
                .into(),
        );
    }
    Ok(next)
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

fn is_transient_lock_error(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(
            err.raw_os_error(),
            Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
        )
}

#[allow(clippy::permissions_set_readonly_false)] // Windows-only module: clears FILE_ATTRIBUTE_READONLY, no Unix mode bits.
fn clear_readonly(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn is_staging_artifact_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    for stem in ["padrelay-next-cli.", "sdl3."] {
        if let Some(rest) = lower.strip_prefix(stem) {
            if rest == "tmp" || rest == "old" {
                return true;
            }
            if let Some(suffix) = rest
                .strip_prefix("tmp.")
                .or_else(|| rest.strip_prefix("old."))
                && !suffix.is_empty()
                && suffix.bytes().all(|b| b.is_ascii_digit())
            {
                return true;
            }
        }
    }
    false
}

fn cleanup_staging_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_staging_artifact_name(name_str) {
            continue;
        }
        let path = entry.path();
        if has_reparse_point(&path).unwrap_or(true) {
            continue;
        }
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.file_type().is_file()
        {
            clear_readonly(&path);
            let _ = fs::remove_file(&path);
        }
    }
}

fn copy_verified(src: &Path, dst: &Path) -> Result<(), (u32, String)> {
    validate_pe_header(src).map_err(|e| (0, e))?;
    if dst.exists() && has_reparse_point(dst).map_err(|e| (err_win32(&e), e.to_string()))? {
        return Err((
            0,
            format!("Refusing symlink or junction at {}", dst.display()),
        ));
    }
    if dst.is_file()
        && let (Ok(a), Ok(b)) = (file_digest(src), file_digest(dst))
        && a == b
    {
        return Ok(());
    }
    let tmp = dst.with_extension(format!("tmp.{}", std::process::id()));
    if tmp.exists() {
        if has_reparse_point(&tmp).map_err(|e| (err_win32(&e), e.to_string()))? {
            return Err((
                0,
                format!("Refusing symlink or junction at {}", tmp.display()),
            ));
        }
        clear_readonly(&tmp);
        let _ = fs::remove_file(&tmp);
    }
    fs::copy(src, &tmp).map_err(|e| {
        (
            err_win32(&e),
            format!("Failed to stage {}: {e}", dst.display()),
        )
    })?;
    if dst.exists() {
        clear_readonly(dst);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match fs::rename(&tmp, dst) {
            Ok(()) => return Ok(()),
            Err(err) if is_transient_lock_error(&err) && Instant::now() < deadline => {
                sleep(Duration::from_millis(100));
            }
            Err(err) if is_transient_lock_error(&err) && dst.exists() => {
                return replace_in_use(&tmp, dst);
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err((
                    err_win32(&err),
                    format!("Failed to install {}: {err}", dst.display()),
                ));
            }
        }
    }
}

// A mapped executable can still be renamed even when replacement was denied.
fn replace_in_use(tmp: &Path, dst: &Path) -> Result<(), (u32, String)> {
    let old = dst.with_extension(format!("old.{}", std::process::id()));
    if old.exists() {
        if has_reparse_point(&old).map_err(|e| {
            let _ = fs::remove_file(tmp);
            (err_win32(&e), e.to_string())
        })? {
            let _ = fs::remove_file(tmp);
            return Err((
                0,
                format!("Refusing symlink or junction at {}", old.display()),
            ));
        }
        clear_readonly(&old);
        let _ = fs::remove_file(&old);
    }
    if let Err(move_err) = fs::rename(dst, &old) {
        let _ = fs::remove_file(tmp);
        return Err((
            err_win32(&move_err),
            format!("Failed to move the old {}: {move_err}", dst.display()),
        ));
    }
    if let Err(replace_err) = fs::rename(tmp, dst) {
        let _ = fs::rename(&old, dst);
        let _ = fs::remove_file(tmp);
        return Err((
            err_win32(&replace_err),
            format!("Failed to install {}: {replace_err}", dst.display()),
        ));
    }
    if fs::remove_file(&old).is_err() {
        let w = wide(&old.to_string_lossy());
        // SAFETY: schedule removal of the still-mapped previous binary on reboot.
        unsafe {
            MoveFileExW(w.as_ptr(), ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
        }
    }
    Ok(())
}

fn open_process_sync(pid: u32) -> Option<WinHandle> {
    if pid == 0 {
        return None;
    }
    // SAFETY: best-effort handle for waiting on the exiting service process; closed on drop.
    let h = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    (!h.is_null()).then_some(WinHandle(h))
}

fn stop_and_wait(svc: ScHandle, timeout: Duration) -> Result<(), (u32, String)> {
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
    let mut proc_handle: Option<WinHandle> = None;
    let mut stop_sent = false;
    let deadline = Instant::now() + timeout;

    loop {
        let ok = unsafe {
            QueryServiceStatusEx(
                svc,
                SC_STATUS_PROCESS_INFO,
                (&mut ssp as *mut ServiceStatusProcess).cast::<u8>(),
                size_of::<ServiceStatusProcess>() as u32,
                &mut needed,
            )
        } != 0;
        if !ok {
            let code = last_win32();
            return Err((
                code,
                format!("Failed to query existing sign-in service status (error {code})."),
            ));
        }
        if proc_handle.is_none() && ssp.process_id != 0 {
            proc_handle = open_process_sync(ssp.process_id);
        }
        if ssp.current_state == SERVICE_STOPPED {
            break;
        }
        if !stop_sent
            && ssp.current_state != SERVICE_START_PENDING
            && ssp.current_state != SERVICE_STOP_PENDING
        {
            if unsafe { ControlService(svc, SERVICE_CONTROL_STOP, &mut st) } != 0 {
                stop_sent = true;
            } else {
                let code = last_win32();
                if code == ERROR_SERVICE_NOT_ACTIVE as u32 {
                    stop_sent = true;
                } else if code != 1061 {
                    // ERROR_SERVICE_CANNOT_ACCEPT_CTRL during a transition
                    return Err((
                        code,
                        format!("Windows could not stop the sign-in service (error {code})."),
                    ));
                }
            }
        }
        if Instant::now() >= deadline {
            return Err((
                0,
                "Timed out waiting for the existing sign-in service to stop.".into(),
            ));
        }
        sleep(Duration::from_millis(50));
    }

    if let Some(proc_guard) = proc_handle {
        let remaining_ms = deadline
            .checked_duration_since(Instant::now())
            .map_or(2000, |d| (d.as_millis() as u32).max(2000));
        // SAFETY: wait for the stopped service process to unmap its executable and DLL.
        let _ = unsafe { WaitForSingleObject(proc_guard.0, remaining_ms) };
    }
    Ok(())
}

pub(crate) fn enable_with_owner(owner_hwnd: isize) -> Result<Status, String> {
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
        return run_elevated_cli("enable", owner_hwnd);
    }
    enable_elevated().map_err(|e| e.message)
}

pub(crate) fn enable_cli() -> Result<Status, (i32, String)> {
    if !is_elevated() {
        return enable_with_owner(0).map_err(|m| (1, m));
    }
    enable_elevated().map_err(|e| (e.exit_code(), e.message))
}

// Only a missing registration permits a fresh install. In particular, do
// not overwrite or remove service files if Windows denied the service handle.
fn open_existing(manager: &ScGuard, access: u32) -> Result<Option<ScGuard>, ManageError> {
    let name = wide(SERVICE_NAME);
    let service = unsafe { OpenServiceW(manager.0, name.as_ptr(), access) };
    if !service.is_null() {
        return Ok(Some(ScGuard(service)));
    }
    let code = last_win32();
    if code == ERROR_SERVICE_DOES_NOT_EXIST as u32 {
        Ok(None)
    } else {
        Err(ManageError::new(
            Step::OpenScm,
            code,
            format!("Could not open the sign-in service (error {code})."),
        ))
    }
}

fn enable_elevated() -> Result<Status, ManageError> {
    if !driver_ready() {
        return Err(ManageError::new(
            Step::DriverMissing,
            0,
            "Install the usbip-win2 driver first before enabling Windows sign-in controller support.",
        ));
    }
    let src_dir = current_source_dir().map_err(|e| ManageError::new(Step::InvalidSource, 0, e))?;
    let src_cli = src_dir.join("PadRelay-Next-CLI.exe");
    let src_sdl = src_dir.join("SDL3.dll");
    validate_pe_header(&src_cli).map_err(|e| ManageError::new(Step::InvalidSource, 0, e))?;
    validate_pe_header(&src_sdl).map_err(|e| ManageError::new(Step::InvalidSource, 0, e))?;

    let trusted = trusted_service_dir().map_err(|e| ManageError::new(Step::UnsafePath, 0, e))?;
    let root = trusted
        .parent()
        .ok_or_else(|| ManageError::new(Step::UnsafePath, 0, "Invalid Program Files directory."))?;
    ensure_safe_directory(root).map_err(|e| ManageError::new(Step::UnsafePath, 0, e))?;
    ensure_safe_directory(&trusted).map_err(|e| ManageError::new(Step::UnsafePath, 0, e))?;

    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_ALL_ACCESS) };
    if manager.is_null() {
        let code = last_win32();
        return Err(ManageError::new(
            Step::OpenScm,
            code,
            format!("Failed to open Windows Service Control Manager (error {code})."),
        ));
    }
    let manager_guard = ScGuard(manager);

    let service_w = wide(SERVICE_NAME);
    let existing_guard = open_existing(&manager_guard, SERVICE_ALL_ACCESS)?;
    if let Some(svc) = &existing_guard {
        stop_and_wait(svc.0, Duration::from_secs(10))
            .map_err(|(code, msg)| ManageError::new(Step::StopService, code, msg))?;
    }

    cleanup_staging_files(&trusted);

    let dst_cli = trusted.join("PadRelay-Next-CLI.exe");
    let dst_sdl = trusted.join("SDL3.dll");
    copy_verified(&src_cli, &dst_cli)
        .map_err(|(code, msg)| ManageError::new(Step::CopyCli, code, msg))?;
    copy_verified(&src_sdl, &dst_sdl)
        .map_err(|(code, msg)| ManageError::new(Step::CopySdl, code, msg))?;
    let notices = src_dir.join("THIRD-PARTY-NOTICES.txt");
    if notices.is_file() && !has_reparse_point(&notices).unwrap_or(true) {
        let _ = fs::copy(&notices, trusted.join("THIRD-PARTY-NOTICES.txt"));
    }

    let cmd_str = format_service_command(&dst_cli)
        .map_err(|e| ManageError::new(Step::ConfigureService, 0, e))?;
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
            let code = last_win32();
            return Err(ManageError::new(
                Step::ConfigureService,
                code,
                format!("Failed to update sign-in service configuration (error {code})."),
            ));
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
            let code = last_win32();
            return Err(ManageError::new(
                Step::ConfigureService,
                code,
                format!("Failed to register the Windows sign-in service (error {code})."),
            ));
        }
        ScGuard(created)
    };

    let mut desc_w = wide(
        "Provides fixed mouse and keyboard controls from a Steam Controller at Windows sign-in and lock screens.",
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
        let code = last_win32();
        if code != ERROR_SERVICE_ALREADY_RUNNING as u32 {
            return Err(ManageError::new(
                Step::StartService,
                code,
                format!(
                    "Registered sign-in service, but Windows could not start it (error {code})."
                ),
            ));
        }
    }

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
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let ok = unsafe {
            QueryServiceStatusEx(
                svc_guard.0,
                SC_STATUS_PROCESS_INFO,
                (&mut ssp as *mut ServiceStatusProcess).cast::<u8>(),
                size_of::<ServiceStatusProcess>() as u32,
                &mut needed,
            )
        } != 0;
        if ok {
            if ssp.current_state == SERVICE_RUNNING {
                let current = status();
                if current == Status::Enabled {
                    return Ok(Status::Enabled);
                }
                return Err(ManageError::new(
                    Step::VerifyFiles,
                    0,
                    "Sign-in service started, but its installed files do not match this PadRelay copy.",
                ));
            }
            if ssp.current_state == SERVICE_STOPPED {
                return Err(ManageError::new(
                    Step::NotRunning,
                    ssp.win32_exit_code,
                    format!(
                        "Sign-in service stopped immediately after starting (error {}).",
                        ssp.win32_exit_code
                    ),
                ));
            }
        }
        sleep(Duration::from_millis(100));
    }
    Err(ManageError::new(
        Step::NotRunning,
        0,
        "Timed out waiting for the sign-in service to finish starting.",
    ))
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

pub(crate) fn disable_with_owner(owner_hwnd: isize) -> Result<Status, String> {
    if !is_elevated() {
        return run_elevated_cli("disable", owner_hwnd);
    }
    disable_elevated().map_err(|e| e.message)
}

pub(crate) fn disable_cli() -> Result<Status, (i32, String)> {
    if !is_elevated() {
        return disable_with_owner(0).map_err(|m| (1, m));
    }
    disable_elevated().map_err(|e| (e.exit_code(), e.message))
}

fn disable_elevated() -> Result<Status, ManageError> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        let code = last_win32();
        return Err(ManageError::new(
            Step::OpenScm,
            code,
            format!("Could not open Windows Services (error {code})."),
        ));
    }
    let manager = ScGuard(manager);
    if let Some(svc) = open_existing(&manager, SERVICE_STOP | SERVICE_QUERY_STATUS | DELETE)? {
        stop_and_wait(svc.0, Duration::from_secs(10))
            .map_err(|(code, msg)| ManageError::new(Step::StopService, code, msg))?;
        if unsafe { DeleteService(svc.0) } == 0 {
            let code = last_win32();
            return Err(ManageError::new(
                Step::DeleteService,
                code,
                format!("Failed to delete the sign-in service (error {code})."),
            ));
        }
    }

    if let Ok(trusted) = trusted_service_dir()
        && trusted
            .parent()
            .is_some_and(|p| !has_reparse_point(p).unwrap_or(true))
        && !has_reparse_point(&trusted).unwrap_or(true)
    {
        cleanup_staging_files(&trusted);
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
    let next = status();
    if next.is_installed() {
        return Err(ManageError::new(
            Step::DeleteService,
            1072,
            "Close Windows Services or restart Windows to finish removing the sign-in service.",
        ));
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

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

    #[test]
    fn structured_exit_codes_roundtrip_and_explain_common_win32_errors() {
        let code = ManageError::new(Step::CopyCli, 32, "busy").exit_code();
        assert!(code > 0);
        let msg = decode_exit_code("enable", code as u32);
        assert!(msg.starts_with("Updating "));
        assert!(msg.contains("PadRelay-Next-CLI.exe"));
        assert!(msg.contains("error 32"));
        assert!(msg.contains("Restart Windows"));

        for (step, win32, needle) in [
            (Step::OpenScm, 5, "Access denied"),
            (Step::StartService, 1053, "did not respond"),
            (Step::StartService, 1058, "disabled"),
            (Step::DeleteService, 1072, "marked for deletion"),
        ] {
            let encoded = ManageError::new(step, win32, "x").exit_code() as u32;
            let action = if step == Step::DeleteService {
                "disable"
            } else {
                "enable"
            };
            let decoded = decode_exit_code(action, encoded);
            assert!(
                decoded.starts_with(if action == "disable" {
                    "Disabling "
                } else {
                    "Updating "
                }),
                "{decoded}"
            );
            assert!(decoded.contains(needle), "{decoded}");
        }
        assert!(decode_exit_code("enable", 42).contains("exit code 42"));
        assert!(decode_exit_code("disable", 42).starts_with("Disabling "));
    }

    #[test]
    fn copy_verified_retries_locked_file() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("src.exe");
        let dst = temp.path().join("PadRelay-Next-CLI.exe");
        fs::write(&src, b"MZnew-binary").unwrap();
        fs::write(&dst, b"MZold-binary").unwrap();

        // Transient exclusive lock released shortly after start.
        let held = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&dst)
            .unwrap();
        let releaser = std::thread::spawn(move || {
            sleep(Duration::from_millis(250));
            drop(held);
        });
        copy_verified(&src, &dst).unwrap();
        releaser.join().unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"MZnew-binary");
    }

    #[test]
    fn replace_in_use_preserves_open_handle_and_installs_new_binary() {
        // With delete sharing a direct rename can succeed, so exercise the
        // fallback explicitly rather than assuming a sharing violation.
        let temp = tempfile::tempdir().unwrap();
        let dst = temp.path().join("PadRelay-Next-CLI.exe");
        let staged = dst.with_extension("tmp");
        fs::write(&dst, b"MZold-binary").unwrap();
        fs::write(&staged, b"MZnewer-binary").unwrap();
        let mut mapped = fs::OpenOptions::new()
            .read(true)
            .share_mode(0x0000_0001 | 0x0000_0004) // FILE_SHARE_READ | FILE_SHARE_DELETE
            .open(&dst)
            .unwrap();
        replace_in_use(&staged, &dst).unwrap();
        let mut old = Vec::new();
        mapped.read_to_end(&mut old).unwrap();
        assert_eq!(old, b"MZold-binary");
        assert_eq!(fs::read(&dst).unwrap(), b"MZnewer-binary");
        assert!(!staged.exists());
        drop(mapped);
        cleanup_staging_files(temp.path());
        assert!(
            !dst.with_extension(format!("old.{}", std::process::id()))
                .exists()
        );
    }

    #[test]
    fn replace_in_use_restores_previous_binary_if_install_fails() {
        let temp = tempfile::tempdir().unwrap();
        let dst = temp.path().join("SDL3.dll");
        fs::write(&dst, b"MZoriginal").unwrap();
        assert!(replace_in_use(&dst.with_extension("missing"), &dst).is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"MZoriginal");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_source_is_never_a_matching_service() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        for name in ["PadRelay-Next-CLI.exe", "SDL3.dll"] {
            fs::write(dst.path().join(name), b"MZbinary").unwrap();
        }
        assert!(!service_files_match(src.path(), dst.path()));
    }
}

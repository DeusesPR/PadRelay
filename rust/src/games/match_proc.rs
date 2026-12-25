//! Active/running game executable matching for Windows and Linux.
//!
//! - Windows: matches the exact foreground window's process image path via
//!   native Win32 FFI (`GetForegroundWindow`, `GetWindowThreadProcessId`,
//!   `OpenProcess`, `QueryFullProcessImageNameW`).
//! - Linux: scans current-user processes in `/proc` matching native binaries
//!   and Wine/Proton targets while avoiding background helpers and arbitrary
//!   command-line argument false positives.
//!
//! When `executables` is empty, `running` returns `None` immediately without
//! performing any OS calls or `/proc` reads.

#[cfg(any(windows, target_os = "linux", test))]
use std::collections::HashMap;
#[cfg(any(windows, target_os = "linux", test))]
use std::fs;
#[cfg(any(target_os = "linux", test))]
use std::path::Component;
#[cfg(any(windows, target_os = "linux", test))]
use std::path::Path;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
use std::io::Read;

#[cfg(target_os = "linux")]
const MAX_PROC_ENTRIES: usize = 8192;
#[cfg(target_os = "linux")]
const MAX_CMDLINE_BYTES: usize = 16 * 1024;

#[cfg(any(target_os = "linux", test))]
const IGNORED_PROC_BASENAMES: &[&str] = &[
    "wineserver",
    "services.exe",
    "winedevice.exe",
    "plugplay.exe",
    "svchost.exe",
    "rpcss.exe",
    "explorer.exe",
    "conhost.exe",
    "tabtip.exe",
    "start.exe",
    "rundll32.exe",
    "mscorsvw.exe",
    "dxdiag.exe",
    "winedbg.exe",
    "wineboot.exe",
    "winemenubuilder.exe",
    "winecfg.exe",
    "regedit.exe",
    "cmd.exe",
    "powershell.exe",
    "msiexec.exe",
    "steam",
    "steam.exe",
    "steamwebhelper",
    "steamservice.exe",
    "steamerrorreporter",
    "crashhandler.exe",
    "gameoverlayui",
    "fossilize_replay",
];

#[cfg(any(target_os = "linux", test))]
const WINE_BINARIES: &[&str] = &["wine", "wine64", "wine-preloader", "wine64-preloader"];

#[cfg(any(target_os = "linux", test))]
const GAME_WRAPPERS: &[&str] = &[
    "gamemoderun",
    "gamescope",
    "mangohud",
    "umu-run",
    "lutris-wrapper",
    "prime-run",
    "optirun",
    "primusrun",
    "box64",
    "box86",
    "fexinterpreter",
];

/// A match refers to an index in the list passed to [Matcher::new].
/// Keep the active game while PadRelay's own tray or player picker has focus.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Focus {
    PadRelay,
    Game(usize),
    Other,
}

impl From<Option<usize>> for Focus {
    fn from(index: Option<usize>) -> Self {
        index.map_or(Self::Other, Self::Game)
    }
}

/// Build one search index when Play starts. File canonicalization for the
/// user's library must stay off the controller thread and out of every poll.
pub struct Matcher {
    empty: bool,
    #[cfg(windows)]
    paths: WindowsIndex,
    #[cfg(target_os = "linux")]
    paths: ProcIndex,
    #[cfg(all(target_os = "linux", feature = "editor"))]
    display: Option<super::x11::Display>,
    #[cfg(all(target_os = "linux", feature = "editor"))]
    sway: Option<super::sway::Display>,
    fast: bool,
}

impl Matcher {
    pub fn new(executables: &[PathBuf]) -> Self {
        let empty = executables.is_empty();
        Self {
            empty,
            #[cfg(windows)]
            paths: WindowsIndex::new(executables),
            #[cfg(target_os = "linux")]
            paths: ProcIndex::build(executables),
            #[cfg(all(target_os = "linux", feature = "editor"))]
            display: if empty {
                None
            } else {
                super::x11::Display::open()
            },
            #[cfg(all(target_os = "linux", feature = "editor"))]
            sway: (!empty).then(super::sway::Display::open).flatten(),
            fast: cfg!(windows),
        }
    }

    /// Only use the shorter interval if the OS supplied a specific process.
    pub fn interval(&self) -> std::time::Duration {
        #[cfg(all(target_os = "linux", feature = "editor"))]
        if self.sway.is_some() && self.display.is_none() {
            return std::time::Duration::from_millis(450);
        }
        std::time::Duration::from_millis(if self.fast { 180 } else { 1200 })
    }

    pub(super) fn can_identify_foreground(&self) -> bool {
        #[cfg(all(target_os = "linux", feature = "editor"))]
        return self.display.is_some() || self.sway.is_some();
        #[cfg(not(all(target_os = "linux", feature = "editor")))]
        cfg!(windows)
    }

    pub fn poll(&mut self) -> Focus {
        self.lookup(false)
    }

    /// Starting play is different from selecting a profile during play.
    /// A running game is never proof that the player switched to it.
    pub(super) fn foreground(&mut self) -> Focus {
        self.lookup(true)
    }

    fn lookup(&mut self, foreground_only: bool) -> Focus {
        #[cfg(not(target_os = "linux"))]
        let _ = foreground_only;
        if self.empty {
            return Focus::Other;
        }
        #[cfg(windows)]
        {
            let Some(pid) = foreground_pid() else {
                return Focus::Other;
            };
            if pid == std::process::id() {
                return Focus::PadRelay;
            }
            let path = win_executable(pid);
            self.paths.find(path.as_deref()).into()
        }
        #[cfg(target_os = "linux")]
        {
            #[cfg(feature = "editor")]
            let pid = match &self.display {
                Some(x11) => x11.pid(),
                None => self.sway.as_ref().and_then(super::sway::Display::pid),
            };
            #[cfg(not(feature = "editor"))]
            let pid = None;
            self.fast = foreground_only || pid.is_some();
            if foreground_only && pid.is_none() {
                return Focus::Other;
            }
            self.paths.search(
                Path::new("/proc"),
                std::process::id(),
                unsafe { libc::geteuid() },
                pid,
            )
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            Focus::Other
        }
    }
}

// ---------------------------------------------------------------------------
// Windows foreground matching
// ---------------------------------------------------------------------------

#[cfg(any(windows, test))]
struct WindowsIndex {
    exact: HashMap<String, usize>,
    canonical: HashMap<String, usize>,
    last: Option<(PathBuf, Option<usize>)>,
}

#[cfg(any(windows, test))]
impl WindowsIndex {
    fn new(executables: &[PathBuf]) -> Self {
        let mut exact = HashMap::new();
        let mut canonical = HashMap::new();
        for (i, exe) in executables.iter().enumerate() {
            let key = normalize_windows_path(exe);
            if key.is_empty() {
                continue;
            }
            exact.entry(key).or_insert(i);
            if let Ok(p) = fs::canonicalize(exe) {
                canonical.entry(normalize_windows_path(&p)).or_insert(i);
            }
        }
        Self {
            exact,
            canonical,
            last: None,
        }
    }

    fn find(&mut self, path: Option<&Path>) -> Option<usize> {
        let path = path?;
        if let Some((last, hit)) = &self.last
            && last == path
        {
            return *hit;
        }
        let key = normalize_windows_path(path);
        let hit = self.exact.get(&key).copied().or_else(|| {
            if self.canonical.is_empty() {
                return None;
            }
            // Also match an image that was saved under a symlink or 8.3 name.
            if let Some(&i) = self.canonical.get(&key) {
                return Some(i);
            }
            let real = fs::canonicalize(path).ok()?;
            self.canonical.get(&normalize_windows_path(&real)).copied()
        });
        self.last = Some((path.into(), hit));
        hit
    }
}

#[cfg(test)]
pub(crate) fn match_windows_foreground(
    foreground: &Path,
    executables: &[PathBuf],
) -> Option<usize> {
    WindowsIndex::new(executables).find(Some(foreground))
}

#[cfg(any(windows, test))]
pub(crate) fn normalize_windows_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix(r"\??\"))
        .unwrap_or(trimmed);
    let replaced = stripped.replace('/', "\\");
    // Lexical normalization of `.` and `..` components.
    let mut prefix = String::new();
    let rest = if replaced.len() >= 3
        && replaced.as_bytes()[0].is_ascii_alphabetic()
        && replaced.as_bytes()[1] == b':'
        && replaced.as_bytes()[2] == b'\\'
    {
        prefix.push(replaced.as_bytes()[0].to_ascii_lowercase() as char);
        prefix.push_str(":\\");
        &replaced[3..]
    } else {
        replaced.as_str()
    };

    let mut stack: Vec<&str> = Vec::new();
    for seg in rest.split('\\') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            s => stack.push(s),
        }
    }
    let joined = stack.join("\\").to_ascii_lowercase();
    if prefix.is_empty() {
        joined
    } else {
        format!("{prefix}{joined}")
    }
}

/// The process that owns the window in front.
#[cfg(windows)]
pub fn foreground_pid() -> Option<u32> {
    type Hwnd = *mut std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> Hwnd;
        fn GetWindowThreadProcessId(hwnd: Hwnd, process_id: *mut u32) -> u32;
    }

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    (pid != 0).then_some(pid)
}

#[cfg(windows)]
pub fn process_open(pid: u32) -> bool {
    win_executable(pid).is_some()
}

#[cfg(windows)]
pub(crate) fn win_executable(pid: u32) -> Option<PathBuf> {
    use std::ffi::c_void;

    type Handle = *mut c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const MAX_PATH_UNITS: usize = 32_768;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> Handle;
        fn QueryFullProcessImageNameW(
            process: Handle,
            flags: u32,
            exe_name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(object: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    struct ProcessHandle(Handle);
    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    let raw_handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw_handle.is_null() {
        return None;
    }
    let handle = ProcessHandle(raw_handle);

    let mut capacity = 512usize;
    loop {
        let mut buf = vec![0u16; capacity];
        let mut size = capacity as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle.0, 0, buf.as_mut_ptr(), &mut size) };
        if ok != 0 && size > 0 {
            let s = String::from_utf16_lossy(&buf[..size as usize]);
            return Some(PathBuf::from(s));
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_INSUFFICIENT_BUFFER && capacity < MAX_PATH_UNITS {
            capacity = (capacity * 2).min(MAX_PATH_UNITS);
            continue;
        }
        return None;
    }
}

// ---------------------------------------------------------------------------
// Linux /proc matching (native + Wine/Proton)
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "linux", test))]
pub(crate) struct ProcIndex {
    exact: HashMap<String, usize>,
    drive_c: HashMap<String, usize>,
}

#[cfg(any(target_os = "linux", test))]
impl ProcIndex {
    pub(crate) fn build(executables: &[PathBuf]) -> Self {
        let mut exact = HashMap::new();
        let mut drive_c = HashMap::new();

        for (idx, exe) in executables.iter().enumerate() {
            let raw = exe.to_string_lossy();
            let norm = normalize_linux_exe_key(&raw);
            if !norm.is_empty() {
                exact.entry(norm).or_insert(idx);
            }
            if let Ok(canon) = fs::canonicalize(exe) {
                let cnorm = normalize_linux_exe_key(&canon.to_string_lossy());
                if !cnorm.is_empty() {
                    exact.entry(cnorm).or_insert(idx);
                }
            }
            if let Some(dc) = drive_c_suffix(&raw) {
                drive_c.entry(dc).or_insert(idx);
            }
        }

        Self { exact, drive_c }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn is_empty(&self) -> bool {
        self.exact.is_empty() && self.drive_c.is_empty()
    }

    /// Evaluate a single process's `exe` symlink, `cmdline` arguments, and optional `cwd`.
    /// Returns `(priority, index)` where priority 1 is exact path and priority 2 is `drive_c` suffix.
    pub(crate) fn match_process(
        &self,
        exe_link: Option<&str>,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Option<(u8, usize)> {
        if args.is_empty() {
            return None;
        }
        let first_tok = split_wine_exe_token(&args[0]);
        let first_bn = extract_basename(first_tok).to_ascii_lowercase();
        if is_ignored_proc_basename(&first_bn) {
            return None;
        }

        let exe_bn = exe_link
            .map(|s| extract_basename(s).to_ascii_lowercase())
            .unwrap_or_default();
        if !exe_bn.is_empty() && is_ignored_proc_basename(&exe_bn) {
            return None;
        }

        let mut candidates: Vec<String> = Vec::with_capacity(4);
        if let Some(link) = exe_link
            && !is_wine_or_wrapper(&exe_bn)
        {
            candidates.push(link.to_owned());
        }

        extract_target_candidates(args, &exe_bn, cwd, &mut candidates);

        let mut best: Option<(u8, usize)> = None;
        for cand in candidates {
            let bn = extract_basename(&cand).to_ascii_lowercase();
            if bn.is_empty() || is_ignored_proc_basename(&bn) {
                continue;
            }
            let key = normalize_linux_exe_key(&cand);
            if let Some(&idx) = self.exact.get(&key) {
                let hit = (1u8, idx);
                if best.is_none_or(|b| hit < b) {
                    best = Some(hit);
                }
                continue;
            }
            if !self.drive_c.is_empty()
                && let Some(dc) = drive_c_suffix(&cand)
                && let Some(&idx) = self.drive_c.get(&dc)
            {
                let hit = (2u8, idx);
                if best.is_none_or(|b| hit < b) {
                    best = Some(hit);
                }
            }
        }
        best
    }
}

#[cfg(target_os = "linux")]
impl ProcIndex {
    fn match_dir(&self, dir: &Path, uid: u32) -> Option<(u8, usize)> {
        use std::os::unix::fs::MetadataExt;

        let meta = fs::symlink_metadata(dir).ok()?;
        if !meta.is_dir() || meta.uid() != uid {
            return None;
        }
        let exe_link = read_proc_exe(&dir.join("exe"));
        let args = read_proc_cmdline(&dir.join("cmdline"))?;
        let cwd = fs::read_link(dir.join("cwd")).ok();
        self.match_process(exe_link.as_deref(), &args, cwd.as_deref())
    }

    pub(super) fn search(
        &self,
        proc_root: &Path,
        my_pid: u32,
        uid: u32,
        foreground: Option<u32>,
    ) -> Focus {
        if self.is_empty() {
            return Focus::Other;
        }
        if let Some(pid) = foreground {
            if pid == my_pid {
                return Focus::PadRelay;
            }
            // On X11 the focused application is authoritative. Do not map
            // desktop apps when a profiled game is running in the background.
            return self
                .match_dir(&proc_root.join(pid.to_string()), uid)
                .map(|(_, i)| i)
                .into();
        }
        // Wayland and window managers without EWMH use the bounded
        // current-user scan. Match ties deterministically by profile order.
        let Ok(rd) = fs::read_dir(proc_root) else {
            return Focus::Other;
        };
        let mut best = None;
        for entry in rd.flatten().take(MAX_PROC_ENTRIES) {
            let name = entry.file_name();
            let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            if pid == my_pid {
                continue;
            }
            if let Some(hit) = self.match_dir(&entry.path(), uid) {
                if hit == (1, 0) {
                    return Focus::Game(0);
                }
                if best.is_none_or(|b| hit < b) {
                    best = Some(hit);
                }
            }
        }
        best.map(|(_, i)| i).into()
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn read_proc_cmdline(path: &Path) -> Option<Vec<String>> {
    let file = fs::File::open(path).ok()?;
    let mut raw = Vec::new();
    file.take(MAX_CMDLINE_BYTES as u64)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.is_empty() {
        return None;
    }
    let args: Vec<String> = raw
        .split(|&b| b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    if args.is_empty() { None } else { Some(args) }
}

#[cfg(target_os = "linux")]
fn read_proc_exe(path: &Path) -> Option<String> {
    let link = fs::read_link(path).ok()?;
    let s = link.to_string_lossy();
    Some(s.strip_suffix(" (deleted)").unwrap_or(&s).to_owned())
}

#[cfg(any(target_os = "linux", test))]
fn is_ignored_proc_basename(lower_bn: &str) -> bool {
    IGNORED_PROC_BASENAMES.contains(&lower_bn)
}

#[cfg(any(target_os = "linux", test))]
fn is_wine_binary(lower_bn: &str) -> bool {
    WINE_BINARIES.contains(&lower_bn)
}

#[cfg(any(target_os = "linux", test))]
fn is_game_wrapper(lower_bn: &str) -> bool {
    GAME_WRAPPERS.contains(&lower_bn)
}

#[cfg(any(target_os = "linux", test))]
fn is_wine_or_wrapper(lower_bn: &str) -> bool {
    is_wine_binary(lower_bn) || is_game_wrapper(lower_bn) || lower_bn == "proton"
}

/// Extract ONLY the actual target executable(s) from `args`, unwrapping known
/// Wine/Proton/game-launcher wrappers without scanning arbitrary arguments.
#[cfg(any(target_os = "linux", test))]
fn extract_target_candidates(
    args: &[String],
    exe_bn: &str,
    cwd: Option<&Path>,
    out: &mut Vec<String>,
) {
    let mut pos = 0usize;
    let mut hops = 0usize;

    while pos < args.len() && hops < 8 {
        hops += 1;
        let tok = split_wine_exe_token(&args[pos]);
        let bn = extract_basename(tok).to_ascii_lowercase();

        // Case 1: `python3 /path/to/proton waitforexitandrun /path/to/game.exe ...`
        if (bn == "python" || bn == "python3" || bn.starts_with("python3.")) && pos + 1 < args.len()
        {
            let mut next = pos + 1;
            while next < args.len() && args[next].starts_with('-') {
                next += 1;
            }
            if next < args.len() && extract_basename(&args[next]).eq_ignore_ascii_case("proton") {
                pos = next;
                continue;
            }
            // Arbitrary python script: do not scan its arguments.
            break;
        }

        // Case 2: `proton [flags] (run|waitforexitandrun) <target_exe> [game args...]`
        if bn == "proton" {
            if let Some(sub_idx) = args[pos + 1..].iter().position(|a| {
                a.eq_ignore_ascii_case("run") || a.eq_ignore_ascii_case("waitforexitandrun")
            }) {
                let target_idx = pos + 1 + sub_idx + 1;
                if target_idx < args.len() {
                    push_candidate_with_cwd(split_wine_exe_token(&args[target_idx]), cwd, out);
                }
            }
            break;
        }

        // Case 3: `wine` / `wine64` / `wine-preloader` / `wine64-preloader`
        // When invoked as `wine /path/to/game.exe --flag`, take only the first
        // non-flag argument after wine.
        if is_wine_binary(&bn) {
            let mut next = pos + 1;
            while next < args.len() && args[next].starts_with('-') {
                next += 1;
            }
            if next < args.len() {
                let target = split_wine_exe_token(&args[next]);
                let target_bn = extract_basename(target).to_ascii_lowercase();
                if is_wine_binary(&target_bn) {
                    pos = next;
                    continue;
                }
                push_candidate_with_cwd(target, cwd, out);
            }
            break;
        }

        // Case 4: Known game wrappers (`gamemoderun`, `gamescope -- ...`, `mangohud`, etc.)
        if is_game_wrapper(&bn) {
            if bn == "gamescope" {
                if let Some(sep) = args[pos + 1..].iter().position(|a| a == "--") {
                    pos = pos + 1 + sep + 1;
                    continue;
                }
                break;
            }
            let mut next = pos + 1;
            while next < args.len() && args[next].starts_with('-') {
                next += 1;
            }
            pos = next;
            continue;
        }

        // Case 5: Direct executable in argv[0] (native or Wine preloader rewriting argv[0]
        // to `Z:\path\to\Game.exe` or `C:\Games\Game.exe` or `Game.exe`).
        if pos == 0 || is_wine_binary(exe_bn) {
            push_candidate_with_cwd(tok, cwd, out);
        } else {
            // Reached the wrapped command after unwrapping a game wrapper.
            push_candidate_with_cwd(tok, cwd, out);
        }
        break;
    }
}

#[cfg(any(target_os = "linux", test))]
fn push_candidate_with_cwd(tok: &str, cwd: Option<&Path>, out: &mut Vec<String>) {
    let trimmed = tok.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return;
    }
    out.push(trimmed.to_owned());
    // If Wine/native argv[0] is a relative path (e.g. `Game.exe` or `.\Game.exe`),
    // also resolve against `/proc/<pid>/cwd` for exact path matching.
    if let Some(cwd_path) = cwd {
        let is_windows_drive = trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/');
        if !trimmed.starts_with('/') && !is_windows_drive {
            let rel = trimmed.replace('\\', "/");
            let joined = cwd_path.join(rel);
            out.push(joined.to_string_lossy().into_owned());
        }
    }
}

/// Handle Wine's occasional `"Z:\path\Game.exe -fullscreen"` single-token `argv[0]`.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn split_wine_exe_token(token: &str) -> &str {
    let lower = token.to_ascii_lowercase();
    if let Some(idx) = lower.find(".exe ") {
        return &token[..idx + 4];
    }
    token
}

#[cfg(any(target_os = "linux", test))]
fn extract_basename(path_or_name: &str) -> &str {
    let s = path_or_name
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_end_matches(['/', '\\']);
    match s.rfind(['/', '\\']) {
        Some(pos) => &s[pos + 1..],
        None => s,
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn normalize_linux_fs_path(raw: &str) -> String {
    let s = raw.trim().trim_matches('"').trim_matches('\'');
    if s.is_empty() {
        return String::new();
    }
    let converted = if s.len() >= 3
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.as_bytes()[1] == b':'
        && (s.as_bytes()[2] == b'\\' || s.as_bytes()[2] == b'/')
    {
        let drive = s.as_bytes()[0].to_ascii_lowercase() as char;
        let rest = s[2..].replace('\\', "/");
        if drive == 'z' {
            rest
        } else {
            format!("{drive}:{rest}")
        }
    } else {
        s.replace('\\', "/")
    };

    // Collapse duplicate slashes and lexical `.` / `..`.
    let is_abs = converted.starts_with('/');
    let mut drive_prefix = None;
    let body = if converted.len() >= 3 && converted.as_bytes()[1] == b':' {
        drive_prefix = Some(&converted[..2]);
        &converted[2..]
    } else {
        converted.as_str()
    };

    let mut stack: Vec<&str> = Vec::new();
    for comp in Path::new(body).components() {
        match comp {
            Component::Normal(p) => {
                if let Some(seg) = p.to_str() {
                    stack.push(seg);
                }
            }
            Component::ParentDir => {
                stack.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    let joined = stack.join("/");
    if let Some(dp) = drive_prefix {
        format!("{dp}/{joined}")
    } else if is_abs {
        format!("/{joined}")
    } else {
        joined
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn normalize_linux_exe_key(raw: &str) -> String {
    let norm = normalize_linux_fs_path(raw);
    if norm.is_empty() {
        return norm;
    }
    if norm.to_ascii_lowercase().ends_with(".exe")
        || (norm.len() >= 2 && norm.as_bytes()[1] == b':')
    {
        norm.to_ascii_lowercase()
    } else {
        norm
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn drive_c_suffix(raw: &str) -> Option<String> {
    let norm = normalize_linux_fs_path(raw).to_ascii_lowercase();
    if let Some(rest) = norm.strip_prefix("c:/")
        && !rest.is_empty()
    {
        return Some(format!("drive_c/{rest}"));
    }
    if let Some(idx) = norm.find("/drive_c/") {
        let rest = &norm[idx + 1..];
        if rest.len() > "drive_c/".len() {
            return Some(rest.to_owned());
        }
    }
    None
}

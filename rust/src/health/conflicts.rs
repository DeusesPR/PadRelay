//! Read-only, on-demand detection of known potentially conflicting controller software.
//!
//! Only curated known conflict entries are matched in memory using a fixed-size
//! boolean table. Arbitrary process lists, command lines, PIDs, and file paths
//! are never retained, returned, or logged.

use crate::health::{Line, State};

#[cfg(any(target_os = "linux", test))]
use std::fs;
#[cfg(any(target_os = "linux", test))]
use std::io::Read;
#[cfg(any(target_os = "linux", test))]
use std::path::Path;

#[cfg(any(target_os = "linux", test))]
const MAX_PROC_ENTRIES: usize = 8192;
#[cfg(any(target_os = "linux", test))]
const MAX_COMM_BYTES: usize = 256;
#[cfg(any(target_os = "linux", test))]
const MAX_CMDLINE_BYTES: usize = 4096;

pub(crate) struct ConflictSpec {
    pub(crate) name: &'static str,
    pub(crate) note: &'static str,
    pub(crate) images: &'static [&'static str],
}

/// Curated list of controller remappers and input wrappers that commonly
/// compete with PadRelay for Steam Controller input.
pub(crate) const KNOWN_CONFLICTS: &[ConflictSpec] = &[
    ConflictSpec {
        name: "Steam",
        note: "Steam Input or Desktop Layout can grab your controller.",
        images: &["steam.exe", "steam"],
    },
    ConflictSpec {
        name: "DS4Windows",
        note: "Controller remapping tool.",
        images: &["ds4windows.exe"],
    },
    ConflictSpec {
        name: "reWASD",
        note: "Controller remapping tool.",
        images: &["rewasd.exe", "rewasdgui.exe", "rewasdengine.exe"],
    },
    ConflictSpec {
        name: "JoyToKey",
        note: "Controller-to-keyboard remapper.",
        images: &["joytokey.exe"],
    },
    ConflictSpec {
        name: "AntiMicroX",
        note: "Controller-to-keyboard remapper.",
        images: &["antimicrox.exe", "antimicro.exe", "antimicrox", "antimicro"],
    },
    ConflictSpec {
        name: "Xpadder",
        note: "Controller-to-keyboard remapper.",
        images: &["xpadder.exe"],
    },
    ConflictSpec {
        name: "x360ce",
        note: "Xbox controller emulator.",
        images: &["x360ce.exe", "x360ce_x64.exe"],
    },
    ConflictSpec {
        name: "GlosSI",
        note: "Steam Input bridge.",
        images: &["glossi.exe", "glossc.exe"],
    },
    ConflictSpec {
        name: "Controller Companion",
        note: "Desktop controller mapper.",
        images: &["controllercompanion.exe"],
    },
    ConflictSpec {
        name: "DualSenseX",
        note: "Controller remapping tool.",
        images: &["dsx.exe", "dualsensex.exe"],
    },
    ConflictSpec {
        name: "BetterJoy",
        note: "Controller driver wrapper.",
        images: &["betterjoy.exe", "betterjoyforcemu.exe"],
    },
    ConflictSpec {
        name: "HidHide",
        note: "Device hiding utility; check that your Steam Controller isn't hidden.",
        images: &["hidhideclient.exe"],
    },
    ConflictSpec {
        name: "Input Remapper",
        note: "Linux input remapping tool.",
        images: &[
            "input-remapper-gtk",
            "input-remapper-service",
            "input-remapper-daemon",
        ],
    },
    ConflictSpec {
        name: "SC-Controller",
        note: "Steam Controller remapping tool.",
        images: &["sc-controller", "scc-daemon"],
    },
    ConflictSpec {
        name: "Handheld Daemon",
        note: "Handheld controller daemon.",
        images: &["hhd"],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ConflictApp {
    pub(crate) name: &'static str,
    pub(crate) note: &'static str,
}

/// Matches process basenames in memory without storing or logging arbitrary
/// process lists. Deduplication is guaranteed by the fixed boolean table.
pub(crate) struct ConflictMatcher {
    found: [bool; KNOWN_CONFLICTS.len()],
}

impl ConflictMatcher {
    pub(crate) fn new() -> Self {
        Self {
            found: [false; KNOWN_CONFLICTS.len()],
        }
    }

    pub(crate) fn observe(&mut self, image_name: &str) {
        let trimmed = image_name.trim();
        if trimmed.is_empty() {
            return;
        }
        let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed).trim();
        if base.is_empty() {
            return;
        }
        let lower = base.to_ascii_lowercase();
        for (idx, spec) in KNOWN_CONFLICTS.iter().enumerate() {
            if !self.found[idx] && spec.images.contains(&lower.as_str()) {
                self.found[idx] = true;
                break;
            }
        }
    }

    pub(crate) fn results(&self) -> Vec<ConflictApp> {
        let mut out = Vec::new();
        for (idx, &hit) in self.found.iter().enumerate() {
            if hit {
                out.push(ConflictApp {
                    name: KNOWN_CONFLICTS[idx].name,
                    note: KNOWN_CONFLICTS[idx].note,
                });
            }
        }
        out
    }
}

pub(crate) fn for_source(mut result: Result<Vec<ConflictApp>, ()>, steam_input: bool) -> Line {
    if steam_input {
        let Ok(apps) = &mut result else {
            return Line {
                title: "Couldn’t check other mapping apps".into(),
                detail: "Keep Steam running for Steam Input. Quit any other controller remappers if you see double input.".into(),
                state: State::Info,
            };
        };
        apps.retain(|app| app.name != "Steam");
    }
    evaluate_conflicts(result)
}

pub(crate) fn evaluate_conflicts(result: Result<Vec<ConflictApp>, ()>) -> Line {
    let Ok(conflicts) = result else {
        return Line {
            title: "Couldn't check running apps".to_string(),
            detail: "Couldn't check running apps right now. If controls act strangely, exit Steam or other controller remappers and try again.".to_string(),
            state: State::Info,
        };
    };

    match conflicts.as_slice() {
        [] => Line {
            title: "No conflicting controller apps found".to_string(),
            detail: "No common controller remappers were detected running alongside PadRelay."
                .to_string(),
            state: State::Good,
        },
        [single] => Line {
            title: format!("Potential conflict: {}", single.name),
            detail: format!(
                "{} is running. {} Exit it if your controller stops responding or sends double input.",
                single.name, single.note
            ),
            state: State::Warning,
        },
        many => Line {
            title: "Potential conflicting controller apps".to_string(),
            detail: format!(
                "Running: {}. These apps can grab your controller or cause double input. Exit them if controls act strangely.",
                format_conflict_names(many)
            ),
            state: State::Warning,
        },
    }
}

fn format_conflict_names(apps: &[ConflictApp]) -> String {
    const LIMIT: usize = 4;
    let shown: Vec<&str> = apps.iter().take(LIMIT).map(|a| a.name).collect();
    if apps.len() > LIMIT {
        format!("{}, +{} more", shown.join(", "), apps.len() - LIMIT)
    } else {
        shown.join(", ")
    }
}

pub(crate) fn scan_running_conflicts() -> Result<Vec<ConflictApp>, ()> {
    #[cfg(windows)]
    {
        scan_windows_processes()
    }

    #[cfg(target_os = "linux")]
    {
        scan_proc_dir(Path::new("/proc"), std::process::id())
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err(())
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn scan_proc_dir(proc_root: &Path, self_pid: u32) -> Result<Vec<ConflictApp>, ()> {
    let entries = fs::read_dir(proc_root).map_err(|_| ())?;
    let mut matcher = ConflictMatcher::new();

    for entry in entries.take(MAX_PROC_ENTRIES) {
        let Ok(entry) = entry else {
            continue;
        };
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        if name_str.is_empty() || !name_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = name_str.parse::<u32>() else {
            continue;
        };
        if pid == self_pid {
            continue;
        }

        let pid_dir = entry.path();
        if let Some(comm) = read_bounded_bytes(&pid_dir.join("comm"), MAX_COMM_BYTES) {
            let comm_str = String::from_utf8_lossy(&comm);
            matcher.observe(&comm_str);
        }
        if let Some(cmdline) = read_bounded_bytes(&pid_dir.join("cmdline"), MAX_CMDLINE_BYTES) {
            let argv0 = cmdline.split(|&b| b == 0).next().unwrap_or(&[]);
            if !argv0.is_empty() {
                let argv0_str = String::from_utf8_lossy(argv0);
                matcher.observe(&argv0_str);
            }
        }
    }

    Ok(matcher.results())
}

#[cfg(any(target_os = "linux", test))]
fn read_bounded_bytes(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

#[cfg(windows)]
fn scan_windows_processes() -> Result<Vec<ConflictApp>, ()> {
    let mut matcher = ConflictMatcher::new();
    visit_processes(|_, name| matcher.observe(name))?;
    Ok(matcher.results())
}

#[cfg(windows)]
pub(crate) fn visit_processes(mut visit: impl FnMut(u32, &str)) -> Result<(), ()> {
    use std::ffi::c_void;
    use std::mem::size_of;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
    const ERROR_NO_MORE_FILES: u32 = 18;
    const MAX_PATH: usize = 260;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; MAX_PATH],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
        fn Process32FirstW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    struct SnapshotGuard(*mut c_void);
    impl Drop for SnapshotGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
        return Err(());
    }
    let _guard = SnapshotGuard(snapshot);

    let mut entry = ProcessEntry32W {
        dw_size: size_of::<ProcessEntry32W>() as u32,
        cnt_usage: 0,
        th32_process_id: 0,
        th32_default_heap_id: 0,
        th32_module_id: 0,
        cnt_threads: 0,
        th32_parent_process_id: 0,
        pc_pri_class_base: 0,
        dw_flags: 0,
        sz_exe_file: [0u16; MAX_PATH],
    };

    let self_pid = std::process::id();

    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
    while ok != 0 {
        if entry.th32_process_id != self_pid {
            let len = entry
                .sz_exe_file
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.sz_exe_file.len());
            let name = String::from_utf16_lossy(&entry.sz_exe_file[..len]);
            visit(entry.th32_process_id, &name);
        }
        entry.dw_size = size_of::<ProcessEntry32W>() as u32;
        ok = unsafe { Process32NextW(snapshot, &mut entry) };
    }

    let err = unsafe { GetLastError() };
    if err != 0 && err != ERROR_NO_MORE_FILES {
        return Err(());
    }

    Ok(())
}

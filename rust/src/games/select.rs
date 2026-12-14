//! Plausible game executable selection, filtering, ranking, and validation.
//!
//! Keeps automatic discovery bounded and local-only, avoiding uninstallers,
//! crash handlers, anti-cheat bootstrappers, redistributables, and support
//! directories.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

#[cfg(unix)]
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const MAX_DIRS: usize = 64;
const MAX_FILES: usize = 128;
const MAX_ENTRIES: usize = 8192;
const MAX_DEPTH: usize = 3;

/// Return `true` if `path` is a valid, existing local executable suitable for
/// manual game selection.
///
/// Constraints:
/// - `path` must be absolute and must not contain NUL bytes.
/// - `path` must resolve to an existing regular file (directories, sockets,
///   FIFOs, and missing paths are rejected).
/// - On Windows, the file must have a `.exe` extension (case-insensitive) and
///   must not reference an NTFS alternate data stream (`:` after the drive
///   letter).
/// - On Linux/Unix, the file must either have a `.exe` extension
///   (case-insensitive, to support Wine/Proton titles without Unix `+x` bits)
///   or have at least one Unix execute permission bit set (`mode & 0o111 != 0`)
///   while not being a shared library (`.so`, `.so.*`, `.dll`).
pub fn valid_executable(path: &Path) -> bool {
    if !path.is_absolute() || path.file_name().is_none() {
        return false;
    }
    if has_nul(path) {
        return false;
    }
    #[cfg(windows)]
    {
        if has_windows_ads(path) || !has_exe_extension(path) {
            return false;
        }
        fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
    }
    #[cfg(unix)]
    {
        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        if has_exe_extension(path) {
            return true;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if is_shared_library_name(name) {
            return false;
        }
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        false
    }
}

pub(crate) fn has_nul(path: &Path) -> bool {
    path.as_os_str().to_string_lossy().contains('\0')
}

pub(crate) fn has_exe_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

#[cfg(windows)]
pub(crate) fn has_windows_ads(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let rest = if s.len() >= 2 && s.as_bytes()[1] == b':' {
        &s[2..]
    } else {
        &s[..]
    };
    rest.contains(':')
}

#[cfg(unix)]
fn is_shared_library_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".dll") || lower.ends_with(".so") || lower.contains(".so.")
}

/// Check that `path` is a safe local directory for automatic discovery.
///
/// On Windows, rejects UNC shares, mapped network drives, extended-length
/// prefixes, alternate data streams, reparse points/junctions, and offline
/// directories by walking each component from the drive root.
#[cfg(windows)]
pub(crate) fn local_directory(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_RAMDISK: u32 = 6;
    const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root_path_name: *const u16) -> u32;
        fn GetFileAttributesW(file_name: *const u16) -> u32;
    }

    let Some(s) = path.to_str() else {
        return false;
    };
    if s.len() < 3 || s.contains('\0') {
        return false;
    }
    let bytes = s.as_bytes();
    if !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || (bytes[2] != b'\\' && bytes[2] != b'/')
    {
        return false;
    }
    if s[2..].contains(':') {
        return false;
    }

    // Normalize to backslash-separated clean path and reject `..` segments.
    let mut normalized = String::with_capacity(s.len());
    normalized.push(bytes[0].to_ascii_uppercase() as char);
    normalized.push(':');
    normalized.push('\\');
    for seg in s[3..].split(['\\', '/']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return false;
        }
        if normalized.len() > 3 {
            normalized.push('\\');
        }
        normalized.push_str(seg);
    }

    let root_wide: Vec<u16> = Path::new(&normalized[..3])
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let drive_type = unsafe { GetDriveTypeW(root_wide.as_ptr()) };
    if !matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK) {
        return false;
    }

    let mask = FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE;
    let check_prefix = |prefix: &str| -> bool {
        let wide: Vec<u16> = Path::new(prefix)
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        attrs != INVALID_FILE_ATTRIBUTES && (attrs & mask) == FILE_ATTRIBUTE_DIRECTORY
    };

    if normalized.len() == 3 {
        return check_prefix(&normalized);
    }

    // Walk every directory component from the drive root downward so no
    // intermediate junction or reparse point can redirect the scan.
    let mut i = 3;
    let norm_bytes = normalized.as_bytes();
    while i < norm_bytes.len() {
        let next_sep = norm_bytes[i..]
            .iter()
            .position(|&b| b == b'\\')
            .map(|p| i + p)
            .unwrap_or(norm_bytes.len());
        if !check_prefix(&normalized[..next_sep]) {
            return false;
        }
        i = next_sep + 1;
    }
    true
}

#[cfg(not(windows))]
pub(crate) fn local_directory(path: &Path) -> bool {
    if !path.is_absolute() || has_nul(path) {
        return false;
    }
    fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
}

/// Normalize a file or folder name to lowercase ASCII/Unicode alphanumerics so
/// spelling variants such as `Anti-Cheat`, `AntiCheat`, and `anti_cheat` match.
pub(crate) fn game_file_key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Return `true` if a subdirectory name is a known support/redistributable/anti-cheat
/// folder that should not be searched for gameplay executables.
pub(crate) fn is_support_folder(name: &str) -> bool {
    matches!(
        game_file_key(name).as_str(),
        "install"
            | "installer"
            | "installers"
            | "setup"
            | "setups"
            | "prereq"
            | "prereqs"
            | "prerequisites"
            | "commonredist"
            | "redist"
            | "redists"
            | "redistributable"
            | "redistributables"
            | "directx"
            | "vcredist"
            | "support"
            | "supportfiles"
            | "launcher"
            | "launchers"
            | "updater"
            | "crashreporter"
            | "crashreportclient"
            | "anticheat"
            | "easyanticheat"
            | "easyanticheateos"
            | "battleye"
            | "eac"
            | "epiconlineservices"
            | "tools"
            | "utilities"
            | "sdk"
            | "thirdparty"
            | "plugins"
            | "dedicatedserver"
    )
}

/// Return `true` if an executable filename is a known helper, uninstaller,
/// launcher stub, crash handler, or anti-cheat bootstrapper.
pub(crate) fn is_helper_executable(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let base = strip_known_exe_suffix(&lower);
    let key = game_file_key(base);

    if matches!(
        key.as_str(),
        "" | "install"
            | "launch"
            | "launchgame"
            | "startgame"
            | "bootstrap"
            | "patch"
            | "update"
            | "repair"
            | "config"
            | "configure"
            | "settings"
            | "diagnostics"
            | "dxwebsetup"
            | "steam"
            | "steamservice"
            | "galaxyclient"
            | "origin"
            | "msiexec"
            | "wineserver"
            | "fossilizereplay"
            | "steamerrorreporter"
    ) {
        return true;
    }

    const HELPER_SUBSTRINGS: &[&str] = &[
        "unins0",
        "uninstall",
        "installer",
        "setup",
        "vcredist",
        "prereq",
        "anticheat",
        "battleye",
        "startprotectedgame",
        "epiconlineservices",
        "launcher",
        "bootstrapper",
        "patcher",
        "updater",
        "crashreport",
        "crashhandler",
        "crashpad",
        "crashsender",
        "webhelper",
        "dedicatedserver",
    ];
    if HELPER_SUBSTRINGS.iter().any(|part| key.contains(part)) {
        return true;
    }

    key.ends_with("helper")
        || base.ends_with("_be")
        || base.ends_with("_eac")
        || base.ends_with("_eac_eos")
}

fn strip_known_exe_suffix(lower_name: &str) -> &str {
    const SUFFIXES: &[&str] = &[
        ".bin.x86_64",
        ".bin.x86",
        ".x86_64",
        ".x86",
        ".appimage",
        ".exe",
        ".bin",
        ".sh",
    ];
    for suffix in SUFFIXES {
        if let Some(stem) = lower_name.strip_suffix(suffix)
            && !stem.is_empty()
        {
            return stem;
        }
    }
    lower_name
}

/// Strip build/platform suffixes to group related builds of the same title
/// within one installation directory (e.g. `Arena-Win64-Shipping` -> `arena`).
pub(crate) fn game_family(name: &str) -> String {
    let mut key = game_file_key(name);
    const SUFFIXES: &[&str] = &[
        "shipping", "vulkan", "dx12", "dx11", "d3d12", "d3d11", "wingdk", "win64", "win32",
        "linux64", "linux32", "linux", "x8664", "x64", "x86", "client", "game", "bin",
    ];
    loop {
        let before_len = key.len();
        for suffix in SUFFIXES {
            if key != *suffix
                && let Some(stripped) = key.strip_suffix(suffix)
                && !stripped.is_empty()
            {
                key = stripped.to_owned();
            }
        }
        if key.len() == before_len {
            return key;
        }
    }
}

/// Resolve a relative or absolute manifest launch path strictly inside `dir`.
pub(crate) fn relative_file_inside(dir: &Path, raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    #[cfg(windows)]
    let normalized = trimmed.replace('/', "\\");
    #[cfg(not(windows))]
    let normalized = trimmed.replace('\\', "/");

    let candidate = Path::new(&normalized);
    let rel = if candidate.is_absolute() {
        strip_prefix_ci_if_windows(candidate, dir)?
    } else {
        candidate.to_path_buf()
    };

    // Ensure strictly local relative path with no `..`, root, or prefix components.
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                #[cfg(windows)]
                if part.to_string_lossy().contains(':') {
                    return None;
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        return None;
    }
    #[cfg(windows)]
    if !has_exe_extension(&clean) {
        return None;
    }
    Some(clean)
}

fn strip_prefix_ci_if_windows(path: &Path, base: &Path) -> Option<PathBuf> {
    if let Ok(rel) = path.strip_prefix(base) {
        return Some(rel.to_path_buf());
    }
    #[cfg(windows)]
    {
        let p_str = path.to_string_lossy().replace('/', "\\");
        let b_str = base
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_owned();
        if p_str.len() > b_str.len()
            && p_str[..b_str.len()].eq_ignore_ascii_case(&b_str)
            && p_str.as_bytes()[b_str.len()] == b'\\'
        {
            return Some(PathBuf::from(&p_str[b_str.len() + 1..]));
        }
    }
    None
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateKind {
    NativeElf,
    WineExe,
    Script,
}

#[cfg(unix)]
fn classify_linux_candidate(full_path: &Path, name: &str) -> Option<CandidateKind> {
    if has_exe_extension(Path::new(name)) {
        return Some(CandidateKind::WineExe);
    }
    if is_shared_library_name(name) || is_non_executable_extension(name) {
        return None;
    }
    let meta = fs::symlink_metadata(full_path).ok()?;
    if !meta.file_type().is_file() || (meta.permissions().mode() & 0o111) == 0 {
        return None;
    }
    let mut header = [0u8; 4];
    let n = fs::File::open(full_path)
        .and_then(|mut f| f.read(&mut header))
        .unwrap_or(0);
    if n >= 4 && header == *b"\x7fELF" {
        return Some(CandidateKind::NativeElf);
    }
    if n >= 2 && header[0] == b'#' && header[1] == b'!' {
        return Some(CandidateKind::Script);
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".x86_64") || lower.ends_with(".x86") || lower.ends_with(".appimage") {
        return Some(CandidateKind::NativeElf);
    }
    None
}

#[cfg(unix)]
fn is_non_executable_extension(name: &str) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "a" | "acf"
            | "ani"
            | "assets"
            | "ax"
            | "bak"
            | "bank"
            | "bat"
            | "bik"
            | "bk2"
            | "bmp"
            | "bnk"
            | "cab"
            | "cas"
            | "cat"
            | "cfg"
            | "cmd"
            | "conf"
            | "cpl"
            | "css"
            | "csv"
            | "cur"
            | "dat"
            | "dds"
            | "desktop"
            | "dll"
            | "drv"
            | "dylib"
            | "fon"
            | "fsb"
            | "glsl"
            | "gz"
            | "hlsl"
            | "htm"
            | "html"
            | "icns"
            | "ico"
            | "inf"
            | "ini"
            | "jpeg"
            | "jpg"
            | "js"
            | "lib"
            | "lnk"
            | "log"
            | "lua"
            | "manifest"
            | "md"
            | "mp3"
            | "mp4"
            | "msi"
            | "mui"
            | "nls"
            | "o"
            | "ocx"
            | "ogg"
            | "otf"
            | "pak"
            | "pck"
            | "pdb"
            | "pdf"
            | "plist"
            | "png"
            | "ps1"
            | "py"
            | "pyc"
            | "rar"
            | "reg"
            | "resource"
            | "ress"
            | "sav"
            | "sb"
            | "scr"
            | "shader"
            | "sig"
            | "so"
            | "spv"
            | "svg"
            | "sys"
            | "tar"
            | "tga"
            | "tlb"
            | "toc"
            | "ttc"
            | "ttf"
            | "txt"
            | "uasset"
            | "ucas"
            | "umap"
            | "upk"
            | "url"
            | "usm"
            | "utoc"
            | "vbs"
            | "vdf"
            | "vpk"
            | "wad"
            | "wav"
            | "webm"
            | "wem"
            | "xml"
            | "yaml"
            | "yml"
            | "zip"
            | "7z"
    )
}

fn is_skip_asset_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "engine"
            | "assets"
            | "content"
            | "localization"
            | "mods"
            | "saves"
            | "logs"
            | "shaders"
            | "movies"
            | "videos"
            | "audio"
            | "music"
            | "textures"
    )
}

/// Inspect a game installation directory and return plausible game executables
/// ordered from most likely gameplay process to least likely.
///
/// Never launches any file and enforces hard bounds on visited directories,
/// directory entries, and collected files.
pub(crate) fn find_game_executables(
    dir: &Path,
    title: &str,
    store: &str,
    declared_launches: &[&str],
) -> Vec<PathBuf> {
    if !local_directory(dir) {
        return Vec::new();
    }

    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut preferred_dirs: HashSet<String> = [
        "bin", "binaries", "win64", "wingdk", "win32", "linux64", "linux", "x8664", "game",
        "client",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let title_key = game_file_key(title);
    if !title_key.is_empty() {
        preferred_dirs.insert(title_key);
    }

    // 1. Verify store-declared launch targets first (even if nested deeper than MAX_DEPTH).
    for raw in declared_launches.iter().take(MAX_FILES) {
        let Some(rel) = relative_file_inside(dir, raw) else {
            continue;
        };
        if rel.parent().is_some_and(|p| {
            p.components()
                .any(|c| is_support_folder(&c.as_os_str().to_string_lossy()))
        }) {
            continue;
        }
        let full = dir.join(&rel);
        if let Some(parent) = full.parent()
            && !local_directory(parent)
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if classify_linux_candidate(&full, name).is_none() {
                continue;
            }
        }
        try_add_candidate(rel, &mut found, &mut seen, &mut preferred_dirs);
    }
    let declared_count = found.len();

    // 2. Bounded breadth-first scan giving project and binary directories priority.
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((PathBuf::new(), 0));
    let mut visited_dirs = 0usize;
    let mut remaining_entries = MAX_ENTRIES;

    while let Some((rel_dir, depth)) = queue.pop_front() {
        if visited_dirs >= MAX_DIRS || found.len() >= MAX_FILES || remaining_entries == 0 {
            break;
        }
        visited_dirs += 1;

        let full_dir = if rel_dir.as_os_str().is_empty() {
            dir.to_path_buf()
        } else {
            let p = dir.join(&rel_dir);
            if !local_directory(&p) {
                continue;
            }
            p
        };

        let Ok(rd) = fs::read_dir(&full_dir) else {
            continue;
        };

        let mut entries: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
        for entry in rd.flatten() {
            if remaining_entries == 0 {
                break;
            }
            remaining_entries -= 1;
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            entries.push((name, entry.path(), ft));
        }
        // Sort directory entries deterministically for reproducible selection.
        entries.sort_by_key(|a| a.0.to_ascii_lowercase());

        for (name, full_path, ft) in &entries {
            if !ft.is_file() {
                continue;
            }
            #[cfg(windows)]
            let ok = {
                let _ = full_path;
                has_exe_extension(Path::new(name))
            };
            #[cfg(unix)]
            let ok = classify_linux_candidate(full_path, name).is_some();
            #[cfg(not(any(windows, unix)))]
            let ok = {
                let _ = full_path;
                false
            };

            if ok {
                let rel = if rel_dir.as_os_str().is_empty() {
                    PathBuf::from(name)
                } else {
                    rel_dir.join(name)
                };
                try_add_candidate(rel, &mut found, &mut seen, &mut preferred_dirs);
                if found.len() >= MAX_FILES {
                    break;
                }
            }
        }

        if remaining_entries == 0 || found.len() >= MAX_FILES || depth >= MAX_DEPTH {
            continue;
        }

        let mut preferred_children = Vec::new();
        let mut normal_children = Vec::new();
        for (name, _, ft) in entries {
            if !ft.is_dir()
                || name.starts_with('.')
                || is_support_folder(&name)
                || is_skip_asset_dir(&name)
            {
                continue;
            }
            let child_rel = if rel_dir.as_os_str().is_empty() {
                PathBuf::from(&name)
            } else {
                rel_dir.join(&name)
            };
            if preferred_dirs.contains(&game_file_key(&name)) {
                preferred_children.push((child_rel, depth + 1));
            } else {
                normal_children.push((child_rel, depth + 1));
            }
        }
        // Push preferred subdirectories to the front (preserving deterministic order).
        for child in preferred_children.into_iter().rev() {
            if queue.len() + visited_dirs < MAX_DIRS {
                queue.push_front(child);
            }
        }
        for child in normal_children {
            if queue.len() + visited_dirs < MAX_DIRS {
                queue.push_back(child);
            }
        }
    }

    let ranked = rank_game_files(dir, title, store, found, declared_count);
    ranked.into_iter().map(|rel| dir.join(rel)).collect()
}

/// Unrelated utilities can live beside the playable binary. Offer other
/// builds (DX11, DX12, packaged shipping binary) only for the same family.
pub(crate) fn launch_files(
    dir: &Path,
    title: &str,
    store: &str,
    declared_launches: &[&str],
) -> Option<(PathBuf, Vec<PathBuf>)> {
    let family = |p: &Path| {
        let name = p.file_name()?.to_str()?.to_ascii_lowercase();
        let key = game_family(strip_known_exe_suffix(&name));
        (!key.is_empty()).then_some(key)
    };
    let mut ranked = find_game_executables(dir, title, store, declared_launches).into_iter();
    let first = ranked.next()?;
    let id = family(&first);
    let aliases = ranked
        .filter(|path| id.is_some() && family(path) == id)
        .take(15)
        .collect();
    Some((first, aliases))
}

fn try_add_candidate(
    rel: PathBuf,
    found: &mut Vec<PathBuf>,
    seen: &mut HashSet<String>,
    preferred_dirs: &mut HashSet<String>,
) {
    if found.len() >= MAX_FILES {
        return;
    }
    let Some(base) = rel.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    if is_helper_executable(base) {
        return;
    }
    let dedup_key = rel.to_string_lossy().to_ascii_lowercase();
    if !seen.insert(dedup_key) {
        return;
    }
    if rel.parent().is_none_or(|p| p.as_os_str().is_empty()) {
        let stem = strip_known_exe_suffix(&base.to_ascii_lowercase()).to_owned();
        let stem_key = game_file_key(&stem);
        if !stem_key.is_empty() {
            preferred_dirs.insert(stem_key);
        }
    }
    found.push(rel);
}

fn rank_game_files(
    dir: &Path,
    title: &str,
    store: &str,
    paths: Vec<PathBuf>,
    declared: usize,
) -> Vec<PathBuf> {
    if paths.len() < 2 {
        return paths;
    }

    struct Candidate {
        rel: PathBuf,
        family: String,
        priority: i32,
    }

    let mut files = Vec::with_capacity(paths.len());
    let mut manifest_families: HashSet<String> = HashSet::new();
    let mut build_families: HashSet<String> = HashSet::new();
    let title_family = game_family(title);
    let mut title_match = false;

    for (i, rel) in paths.into_iter().enumerate() {
        let base = rel.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let lower_base = base.to_ascii_lowercase();
        let stem = strip_known_exe_suffix(&lower_base);
        let family = game_family(stem);
        let parent_dir = rel.parent().unwrap_or_else(|| Path::new(""));
        let is_root = parent_dir.as_os_str().is_empty();
        let platform = parent_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let packaged = matches!(
            platform.as_str(),
            "win64" | "wingdk" | "win32" | "linux64" | "x86_64"
        );
        let shipping = stem.ends_with("shipping");

        if i < declared {
            manifest_families.insert(family.clone());
        }
        if packaged || shipping {
            build_families.insert(family.clone());
        }
        if !title_family.is_empty() && family == title_family {
            title_match = true;
        }

        let mut priority = if i < declared && !is_root {
            5
        } else if (platform == "wingdk" && store == "Xbox")
            || (platform == "win64" && store != "Xbox")
            || matches!(platform.as_str(), "linux64" | "x86_64")
        {
            4
        } else if packaged {
            3
        } else if shipping {
            2
        } else if i < declared {
            1
        } else {
            0
        };

        priority *= 4;
        if shipping {
            priority += 2;
        }
        #[cfg(unix)]
        {
            // On Linux, prefer compiled ELF/Wine binaries over shell scripts.
            let full = dir.join(&rel);
            match classify_linux_candidate(&full, base) {
                Some(CandidateKind::NativeElf) => priority += 2,
                Some(CandidateKind::WineExe) => priority += 1,
                Some(CandidateKind::Script) | None => {}
            }
        }
        #[cfg(not(unix))]
        let _ = dir;

        files.push(Candidate {
            rel,
            family,
            priority,
        });
    }

    // Without a store target, prefer a matching title, then a packaged build
    // with a matching root stub over other files in the same folder.
    let mut aliases: HashSet<String> = manifest_families;
    if aliases.is_empty() && title_match {
        aliases.insert(title_family);
    }
    if aliases.is_empty() {
        for file in &files {
            let is_root = file.rel.parent().is_none_or(|p| p.as_os_str().is_empty());
            if is_root && build_families.contains(&file.family) {
                aliases.insert(file.family.clone());
            }
        }
    }
    if aliases.is_empty() {
        aliases = build_families;
    }

    // Stable sort preserves store-declared order on ties.
    files.sort_by_key(|a| std::cmp::Reverse(a.priority));

    // Also keep a fallback map in case aliases filter everything (shouldn't happen).
    let mut result = Vec::with_capacity(files.len());
    let mut fallback = HashMap::new();
    for (idx, file) in files.into_iter().enumerate() {
        if aliases.is_empty() || aliases.contains(&file.family) {
            result.push(file.rel);
        } else {
            fallback.insert(idx, file.rel);
        }
    }
    if result.is_empty() {
        let mut rest: Vec<_> = fallback.into_iter().collect();
        rest.sort_by_key(|(idx, _)| *idx);
        result.extend(rest.into_iter().map(|(_, p)| p));
    }
    result
}

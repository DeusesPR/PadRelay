//! Local-only, bounded game discovery across common PC game stores.
//!
//! Supported stores:
//! - Windows: Steam, Epic Games, GOG, Heroic, Xbox (`.GamingRoot`)
//! - Linux: Steam, Heroic (Epic/Legendary, GOG, Sideloaded), Lutris (`*.yml`)
//!
//! Discovery never launches games, spawns subprocesses, accesses the network,
//! or logs raw user paths. Every returned [`GameCandidate`] has a verified
//! plausible game executable on disk.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[cfg(any(windows, test))]
use serde::Deserialize;

use super::GameCandidate;
use super::select::{is_helper_executable, launch_files, local_directory, valid_executable};
use super::vdf::{MAX_VDF_BYTES, parse_vdf};

const MAX_META_BYTES: usize = 2 * 1024 * 1024;
#[cfg(any(target_os = "linux", test))]
const MAX_YAML_BYTES: usize = 256 * 1024;
#[cfg(any(windows, test))]
const MAX_GAMING_ROOT_BYTES: usize = 64 * 1024;
const MAX_CANDIDATES: usize = 512;
const MAX_MANIFEST_FILES: usize = 1024;
const MAX_TITLE_CHARS: usize = 120;

const STEAM_IGNORED_APPIDS: &[u32] = &[
    0, 228_980,   // Steamworks Common Redistributables
    241_100,   // Steam Controller Configs
    858_280,   // Proton 3.7
    961_940,   // Proton 3.16
    1_054_830, // Proton 4.2
    1_070_560, // Steam Linux Runtime
    1_113_280, // Proton 4.11
    1_161_040, // Proton 5.0
    1_245_040, // Proton 5.13
    1_391_110, // Steam Linux Runtime - Soldier
    1_420_170, // Proton 6.3
    1_493_710, // Proton Experimental
    1_580_130, // Proton 7.0
    1_628_350, // Steam Linux Runtime - Sniper
    1_826_330, // Proton EasyAntiCheat Runtime
    1_887_720, // Proton 7.0
    2_180_100, // Proton Hotfix
    2_230_260, // Proton BattlEye Runtime
    2_348_590, // Proton 8.0
    2_805_730, // Proton 9.0
];

/// Discover locally installed games across supported stores on the current OS.
pub(crate) fn discover_all() -> Vec<GameCandidate> {
    let mut catalog = Catalog::default();

    #[cfg(windows)]
    {
        discover_windows(&mut catalog);
    }

    #[cfg(target_os = "linux")]
    {
        discover_linux(&mut catalog);
    }

    catalog.into_sorted()
}

#[derive(Default)]
pub(crate) struct Catalog {
    candidates: Vec<GameCandidate>,
    seen_exes: HashSet<String>,
    seen_installs: HashSet<String>,
}

impl Catalog {
    pub(crate) fn into_sorted(mut self) -> Vec<GameCandidate> {
        self.candidates.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.store.cmp(&b.store))
                .then_with(|| a.executable.cmp(&b.executable))
        });
        self.candidates
    }

    fn at_capacity(&self) -> bool {
        self.candidates.len() >= MAX_CANDIDATES
    }

    /// Add an installation directory, selecting its best verified game executable.
    pub(crate) fn add_install(
        &mut self,
        store: &str,
        raw_title: &str,
        dir: &Path,
        declared_launches: &[&str],
    ) {
        if self.at_capacity() {
            return;
        }
        let Some(title) = sanitize_title(raw_title) else {
            return;
        };
        if !local_directory(dir) {
            return;
        }
        let install_key = format!("{}\0{}", normalize_dedup_path(dir), title.to_lowercase());
        if !self.seen_installs.insert(install_key) {
            return;
        }

        let Some((exe, aliases)) = launch_files(dir, &title, store, declared_launches) else {
            return;
        };
        self.push_verified(store, title, exe, aliases);
    }

    /// Add a direct executable path (e.g. from Heroic sideload or Lutris YAML)
    /// after verifying it exists, is valid, and is not a helper binary.
    pub(crate) fn add_direct_executable(&mut self, store: &str, raw_title: &str, exe: &Path) {
        if self.at_capacity() {
            return;
        }
        let Some(title) = sanitize_title(raw_title) else {
            return;
        };
        if !valid_executable(exe) {
            return;
        }
        let Some(name) = exe.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        if is_helper_executable(name) {
            return;
        }
        self.push_verified(store, title, exe.to_path_buf(), Vec::new());
    }

    fn push_verified(
        &mut self,
        store: &str,
        title: String,
        exe: PathBuf,
        mut aliases: Vec<PathBuf>,
    ) {
        if self.at_capacity() {
            return;
        }
        let key = normalize_dedup_path(&exe);
        if !self.seen_exes.insert(key) {
            return;
        }
        aliases.retain(|a| self.seen_exes.insert(normalize_dedup_path(a)));
        self.candidates.push(GameCandidate {
            aliases,
            title,
            executable: exe,
            store: store.to_owned(),
        });
    }

    /// Scan a Steam root directory (`libraryfolders.vdf` + `appmanifest_*.acf`).
    pub(crate) fn scan_steam_root(&mut self, root: &Path) {
        if self.at_capacity() || !local_directory(root) {
            return;
        }
        let libraries = steam_libraries(root);
        let mut seen_libs: HashSet<String> = HashSet::new();
        for lib in libraries {
            if self.at_capacity() {
                return;
            }
            let apps = lib.join("steamapps");
            if !local_directory(&apps) {
                continue;
            }
            let lib_key = normalize_dedup_path(&apps);
            if !seen_libs.insert(lib_key) {
                continue;
            }
            let Ok(rd) = fs::read_dir(&apps) else {
                continue;
            };
            let mut manifests: Vec<(String, PathBuf)> = rd
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let lower = name.to_ascii_lowercase();
                    if lower.starts_with("appmanifest_") && lower.ends_with(".acf") {
                        Some((lower, e.path()))
                    } else {
                        None
                    }
                })
                .take(MAX_MANIFEST_FILES)
                .collect();
            manifests.sort_by(|a, b| a.0.cmp(&b.0));

            for (lower_name, acf_path) in manifests {
                if self.at_capacity() {
                    return;
                }
                let Some(text) = read_bounded_utf8(&acf_path, MAX_VDF_BYTES) else {
                    continue;
                };
                let parsed = parse_vdf(&text);
                let Some(state) = parsed.get_ci("AppState") else {
                    continue;
                };
                let Some(appid_str) = state.get_str_ci("appid").map(str::trim) else {
                    continue;
                };
                let Ok(appid) = appid_str.parse::<u32>() else {
                    continue;
                };
                if STEAM_IGNORED_APPIDS.contains(&appid)
                    || lower_name != format!("appmanifest_{appid}.acf")
                {
                    continue;
                }
                if let Some(flags_str) = state.get_str_ci("StateFlags").map(str::trim)
                    && !flags_str.is_empty()
                {
                    let Ok(flags) = flags_str.parse::<u32>() else {
                        continue;
                    };
                    // k_EAppStateFullyInstalled = 4
                    if (flags & 4) == 0 {
                        continue;
                    }
                }
                let Some(name) = state.get_str_ci("name") else {
                    continue;
                };
                if is_ignored_steam_name(name) {
                    continue;
                }
                let Some(installdir) = state.get_str_ci("installdir").map(str::trim) else {
                    continue;
                };
                if !is_safe_relative_subpath(installdir) {
                    continue;
                }
                let game_dir = apps.join("common").join(installdir);
                self.add_install("Steam", name, &game_dir, &[]);
            }
        }
    }

    /// Scan Epic Games Launcher `.item` manifest files in `manifests_dir`.
    #[cfg(any(windows, test))]
    pub(crate) fn scan_epic_manifests(&mut self, manifests_dir: &Path) {
        #[derive(Deserialize)]
        struct EpicItem {
            #[serde(rename = "DisplayName", default)]
            display_name: String,
            #[serde(rename = "InstallLocation", default)]
            install_location: String,
            #[serde(rename = "LaunchExecutable", default)]
            launch_executable: String,
            #[serde(rename = "AppName", default)]
            app_name: String,
            #[serde(rename = "MainGameAppName", default)]
            main_game_app_name: String,
            #[serde(rename = "bIsIncompleteInstall", default)]
            incomplete: bool,
        }

        if self.at_capacity() || !local_directory(manifests_dir) {
            return;
        }
        let Ok(rd) = fs::read_dir(manifests_dir) else {
            return;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case("item"))
                    .then_some(p)
            })
            .take(MAX_MANIFEST_FILES)
            .collect();
        files.sort();

        for path in files {
            if self.at_capacity() {
                return;
            }
            let Some(text) = read_bounded_utf8(&path, MAX_META_BYTES) else {
                continue;
            };
            let Ok(item) = serde_json::from_str::<EpicItem>(&text) else {
                continue;
            };
            if item.incomplete {
                continue;
            }
            if !item.main_game_app_name.is_empty()
                && !item.main_game_app_name.eq_ignore_ascii_case(&item.app_name)
            {
                continue;
            }
            let install_dir = Path::new(item.install_location.trim());
            let launch = item.launch_executable.trim();
            let declared: Vec<&str> = if launch.is_empty() {
                Vec::new()
            } else {
                vec![launch]
            };
            self.add_install("Epic Games", &item.display_name, install_dir, &declared);
        }
    }

    /// Scan Heroic Games Launcher config directory (Legendary/Epic, GOG, sideloaded).
    pub(crate) fn scan_heroic_dir(&mut self, heroic_dir: &Path) {
        if self.at_capacity() || !local_directory(heroic_dir) {
            return;
        }

        // 1. Legendary (Epic) installed.json
        self.scan_legendary_installed(&heroic_dir.join("legendaryConfig/legendary/installed.json"));

        // 2. GOG installed.json + optional library.json titles
        let gog_titles = read_heroic_gog_titles(&heroic_dir.join("gog_store/library.json"));
        if let Some(text) =
            read_bounded_utf8(&heroic_dir.join("gog_store/installed.json"), MAX_META_BYTES)
            && let Ok(root) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(list) = root.get("installed").and_then(|v| v.as_array())
        {
            for item in list.iter().take(MAX_MANIFEST_FILES) {
                if self.at_capacity() {
                    return;
                }
                let app_name = item
                    .get("appName")
                    .or_else(|| item.get("app_name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let install_path = item
                    .get("install_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let raw_title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| gog_titles.get(app_name).map(String::as_str))
                    .or_else(|| Path::new(install_path).file_name().and_then(|n| n.to_str()))
                    .unwrap_or_default();
                let exe = item
                    .get("executable")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();

                if !install_path.is_empty() {
                    let declared: Vec<&str> = if exe.is_empty() {
                        Vec::new()
                    } else {
                        vec![exe]
                    };
                    self.add_install("Heroic", raw_title, Path::new(install_path), &declared);
                } else if !exe.is_empty() {
                    self.add_direct_executable("Heroic", raw_title, Path::new(exe));
                }
            }
        }

        // 3. Sideloaded Heroic apps
        if let Some(text) = read_bounded_utf8(
            &heroic_dir.join("sideload_apps/library.json"),
            MAX_META_BYTES,
        ) && let Ok(root) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(games) = root.get("games").and_then(|v| v.as_array())
        {
            for item in games.iter().take(MAX_MANIFEST_FILES) {
                if self.at_capacity() {
                    return;
                }
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let exe = item
                    .get("install")
                    .and_then(|v| v.get("executable"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                let folder = item
                    .get("folder_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                if !exe.is_empty() {
                    self.add_direct_executable("Heroic", title, Path::new(exe));
                } else if !folder.is_empty() {
                    self.add_install("Heroic", title, Path::new(folder), &[]);
                }
            }
        }
    }

    /// Scan a Legendary `installed.json` file (used by Heroic and standalone Legendary).
    pub(crate) fn scan_legendary_installed(&mut self, path: &Path) {
        if self.at_capacity() {
            return;
        }
        let Some(text) = read_bounded_utf8(path, MAX_META_BYTES) else {
            return;
        };
        let Ok(root) = serde_json::from_str::<serde_json::Value>(&text) else {
            return;
        };
        let Some(map) = root.as_object() else {
            return;
        };
        for (app_name, info) in map.iter().take(MAX_MANIFEST_FILES) {
            if self.at_capacity() {
                return;
            }
            let Some(obj) = info.as_object() else {
                continue;
            };
            if obj.get("is_dlc").and_then(|v| v.as_bool()).unwrap_or(false) {
                continue;
            }
            let title = obj
                .get("title")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(app_name.as_str());
            let install_path = obj
                .get("install_path")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .trim();
            let exe = obj
                .get("executable")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .trim();

            if !install_path.is_empty() {
                let declared: Vec<&str> = if exe.is_empty() {
                    Vec::new()
                } else {
                    vec![exe]
                };
                self.add_install("Heroic", title, Path::new(install_path), &declared);
            } else if !exe.is_empty() {
                self.add_direct_executable("Heroic", title, Path::new(exe));
            }
        }
    }

    /// Scan Lutris per-game YAML configuration files (`~/.config/lutris/games/*.yml`).
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn scan_lutris_games_dir(&mut self, games_dir: &Path) {
        if self.at_capacity() || !local_directory(games_dir) {
            return;
        }
        let Ok(rd) = fs::read_dir(games_dir) else {
            return;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| {
                        x.eq_ignore_ascii_case("yml") || x.eq_ignore_ascii_case("yaml")
                    })
                    .then_some(p)
            })
            .take(MAX_MANIFEST_FILES)
            .collect();
        files.sort();

        for yml_path in files {
            if self.at_capacity() {
                return;
            }
            let Some(parsed) = parse_lutris_yaml(&yml_path) else {
                continue;
            };
            if parsed.exe.is_empty() && parsed.working_dir.is_empty() {
                continue;
            }
            let title = if !parsed.name.is_empty() {
                parsed.name
            } else if !parsed.game_slug.is_empty() {
                slug_to_title(&parsed.game_slug)
            } else {
                lutris_filename_to_title(&yml_path)
            };
            if !parsed.working_dir.is_empty() {
                let wd = Path::new(&parsed.working_dir);
                if !parsed.exe.is_empty() {
                    let exe_path = Path::new(&parsed.exe);
                    let resolved = if exe_path.is_absolute() {
                        exe_path.to_path_buf()
                    } else {
                        wd.join(exe_path)
                    };
                    self.add_direct_executable("Lutris", &title, &resolved);
                } else {
                    self.add_install("Lutris", &title, wd, &[]);
                }
            } else {
                self.add_direct_executable("Lutris", &title, Path::new(&parsed.exe));
            }
        }
    }

    /// Scan an Xbox `.GamingRoot` drive root on Windows.
    #[cfg(any(windows, test))]
    pub(crate) fn scan_xbox_drive(&mut self, drive_root: &Path) {
        if self.at_capacity() || !local_directory(drive_root) {
            return;
        }
        let Some(data) = read_bounded_bytes(&drive_root.join(".GamingRoot"), MAX_GAMING_ROOT_BYTES)
        else {
            return;
        };
        let Some(folder) = parse_gaming_root(&data) else {
            return;
        };
        if !is_safe_relative_subpath(&folder) {
            return;
        }
        let games_root = drive_root.join(&folder);
        if !local_directory(&games_root) {
            return;
        }
        let Ok(rd) = fs::read_dir(&games_root) else {
            return;
        };
        let mut entries: Vec<(String, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                if !ft.is_dir() {
                    return None;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if name.eq_ignore_ascii_case("GameSave") {
                    return None;
                }
                Some((name, e.path()))
            })
            .take(MAX_MANIFEST_FILES)
            .collect();
        entries.sort_by_key(|a| a.0.to_ascii_lowercase());

        for (folder_name, game_dir) in entries {
            if self.at_capacity() {
                return;
            }
            let content_dir = game_dir.join("Content");
            if !local_directory(&content_dir) {
                continue;
            }
            let Some(xml_text) =
                read_bounded_utf8(&content_dir.join("MicrosoftGame.config"), MAX_VDF_BYTES)
            else {
                continue;
            };
            let (display_name, executables) = parse_microsoft_game_config(&xml_text);
            if executables.is_empty() {
                continue;
            }
            let title = match display_name {
                Some(t) if !t.is_empty() && !t.to_ascii_lowercase().starts_with("ms-resource:") => {
                    t
                }
                _ => folder_name,
            };
            let refs: Vec<&str> = executables.iter().map(String::as_str).collect();
            self.add_install("Xbox", &title, &content_dir, &refs);
        }
    }
}

fn read_heroic_gog_titles(path: &Path) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let Some(text) = read_bounded_utf8(path, MAX_META_BYTES) else {
        return map;
    };
    let Ok(root) = serde_json::from_str::<serde_json::Value>(&text) else {
        return map;
    };
    let Some(games) = root.get("games").and_then(|v| v.as_array()) else {
        return map;
    };
    for item in games.iter().take(MAX_MANIFEST_FILES * 4) {
        let app_name = item
            .get("app_name")
            .or_else(|| item.get("appName"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .trim();
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !app_name.is_empty()
            && let Some(clean) = sanitize_title(title)
        {
            map.insert(app_name.to_owned(), clean);
        }
    }
    map
}

#[cfg(any(target_os = "linux", test))]
struct LutrisYaml {
    name: String,
    game_slug: String,
    exe: String,
    working_dir: String,
}

#[cfg(any(target_os = "linux", test))]
fn parse_lutris_yaml(path: &Path) -> Option<LutrisYaml> {
    let text = read_bounded_utf8(path, MAX_YAML_BYTES)?;
    let mut out = LutrisYaml {
        name: String::new(),
        game_slug: String::new(),
        exe: String::new(),
        working_dir: String::new(),
    };
    let mut in_game_section = false;
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start_matches(' ').len();
        if indent == 0 {
            in_game_section = trimmed == "game:";
            if let Some((k, v)) = trimmed.split_once(':') {
                let val = unquote_yaml(v);
                match k.trim() {
                    "name" if out.name.is_empty() => out.name = val,
                    "game_slug" if out.game_slug.is_empty() => out.game_slug = val,
                    _ => {}
                }
            }
            continue;
        }
        if in_game_section && let Some((k, v)) = trimmed.split_once(':') {
            let val = unquote_yaml(v);
            match k.trim() {
                "exe" if out.exe.is_empty() && !val.contains('\0') => out.exe = val,
                "working_dir" if out.working_dir.is_empty() && !val.contains('\0') => {
                    out.working_dir = val
                }
                _ => {}
            }
        }
    }
    Some(out)
}

#[cfg(any(target_os = "linux", test))]
fn unquote_yaml(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].trim().to_owned()
    } else {
        s.to_owned()
    }
}

#[cfg(any(target_os = "linux", test))]
fn slug_to_title(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(any(target_os = "linux", test))]
fn lutris_filename_to_title(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    // Strip trailing `-<unix_timestamp>` suffix common in Lutris config filenames.
    let base = match stem.rsplit_once('-') {
        Some((head, tail))
            if !head.is_empty() && tail.len() >= 6 && tail.bytes().all(|b| b.is_ascii_digit()) =>
        {
            head
        }
        _ => stem,
    };
    slug_to_title(base)
}

#[cfg(any(windows, test))]
pub(crate) fn parse_gaming_root(data: &[u8]) -> Option<String> {
    if data.len() < 12 || !data.len().is_multiple_of(2) {
        return None;
    }
    if &data[0..4] != b"RGBX" {
        return None;
    }
    let version = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    if version != 1 {
        return None;
    }
    let mut units = Vec::with_capacity((data.len() - 8) / 2);
    for chunk in data[8..].as_chunks::<2>().0 {
        let u = u16::from_le_bytes([chunk[0], chunk[1]]);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    let folder = String::from_utf16(&units).ok()?;
    let trimmed = folder.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Minimal bounded XML extractor for Xbox `MicrosoftGame.config`.
#[cfg(any(windows, test))]
pub(crate) fn parse_microsoft_game_config(xml: &str) -> (Option<String>, Vec<String>) {
    let mut display_name = None;
    let mut executables = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let Some(rel_start) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        let start = i + rel_start;
        let Some(rel_end) = bytes[start..].iter().position(|&b| b == b'>') else {
            break;
        };
        let end = start + rel_end;
        let tag = xml[start + 1..end].trim();
        i = end + 1;

        if tag.starts_with('/') || tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        let (name, attrs) = match tag.find(|c: char| c.is_ascii_whitespace() || c == '/') {
            Some(pos) => (&tag[..pos], &tag[pos..]),
            None => (tag, ""),
        };
        if name.eq_ignore_ascii_case("ShellVisuals") && display_name.is_none() {
            display_name = extract_xml_attr(attrs, "DefaultDisplayName");
        } else if name.eq_ignore_ascii_case("Executable")
            && let Some(exe) = extract_xml_attr(attrs, "Name")
            && !exe.is_empty()
        {
            executables.push(exe);
        }
    }

    (display_name, executables)
}

#[cfg(any(windows, test))]
fn extract_xml_attr(attrs: &str, wanted: &str) -> Option<String> {
    let mut rest = attrs;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if rest.is_empty() {
            break;
        }
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        rest = &rest[1..];
        let close = rest.find(quote)?;
        let val = &rest[..close];
        rest = &rest[close + 1..];
        if key.eq_ignore_ascii_case(wanted) {
            return Some(unescape_xml(val));
        }
    }
    None
}

#[cfg(any(windows, test))]
fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn sanitize_title(raw: &str) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(MAX_TITLE_CHARS).collect();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    }
}

fn is_ignored_steam_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "proton"
        || lower.starts_with("proton ")
        || lower.starts_with("steam linux runtime")
        || lower == "steamworks common redistributables"
        || lower.starts_with("slr -")
        || lower.starts_with("slr-")
}

fn is_safe_relative_subpath(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return false;
    }
    #[cfg(windows)]
    let norm = trimmed.replace('/', "\\");
    #[cfg(not(windows))]
    let norm = trimmed.replace('\\', "/");

    let mut has_normal = false;
    for comp in Path::new(&norm).components() {
        match comp {
            Component::Normal(part) => {
                #[cfg(windows)]
                if part.to_string_lossy().contains(':') {
                    return false;
                }
                let _ = part;
                has_normal = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

fn normalize_dedup_path(path: &Path) -> String {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = canonical.to_string_lossy();
    #[cfg(windows)]
    {
        s.strip_prefix(r"\\?\")
            .unwrap_or(&s)
            .replace('/', "\\")
            .to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        let owned = s.into_owned();
        if owned.to_ascii_lowercase().ends_with(".exe") {
            owned.to_ascii_lowercase()
        } else {
            owned
        }
    }
}

fn read_bounded_bytes(path: &Path, limit: usize) -> Option<Vec<u8>> {
    #[cfg(windows)]
    let meta = fs::symlink_metadata(path).ok()?;
    #[cfg(not(windows))]
    let meta = fs::metadata(path).ok()?;

    if !meta.file_type().is_file() || meta.len() > limit as u64 {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take((limit as u64) + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > limit {
        return None;
    }
    Some(buf)
}

fn read_bounded_utf8(path: &Path, limit: usize) -> Option<String> {
    let bytes = read_bounded_bytes(path, limit)?;
    let trimmed = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    Some(String::from_utf8_lossy(trimmed).into_owned())
}

// ---------------------------------------------------------------------------
// Platform-specific default root discovery
// ---------------------------------------------------------------------------

pub(crate) fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut libraries = vec![root.to_path_buf()];
    for rel in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
        let vdf_path = root.join(rel);
        let Some(text) = read_bounded_utf8(&vdf_path, MAX_VDF_BYTES) else {
            continue;
        };
        let parsed = parse_vdf(&text);
        let Some(lf) = parsed.get_ci("libraryfolders").and_then(|v| v.as_map()) else {
            continue;
        };
        for (k, val) in lf {
            if k.parse::<u32>().is_err() {
                continue;
            }
            if let Some(p) = val.as_str() {
                let trimmed = p.trim();
                if !trimmed.is_empty() {
                    libraries.push(PathBuf::from(trimmed));
                }
            } else if let Some(p) = val.get_str_ci("path") {
                let trimmed = p.trim();
                if !trimmed.is_empty() {
                    libraries.push(PathBuf::from(trimmed));
                }
            }
        }
    }

    libraries
}

#[cfg(target_os = "linux")]
pub(crate) fn steam_roots() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    // Steam roots
    let mut steam_roots = Vec::new();
    if let Some(ref data) = xdg_data {
        steam_roots.push(data.join("Steam"));
    }
    if let Some(ref h) = home {
        steam_roots.push(h.join(".local/share/Steam"));
        steam_roots.push(h.join(".steam/steam"));
        steam_roots.push(h.join(".steam/debian-installation"));
        steam_roots.push(h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
        steam_roots.push(h.join("snap/steam/common/.local/share/Steam"));
    }

    steam_roots
}
#[cfg(windows)]
pub(crate) fn steam_roots() -> Vec<PathBuf> {
    // 1. Steam
    let mut steam_roots = Vec::new();
    if let Some(path) = win_reg_read_string(
        win_reg::HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Valve\Steam",
        "InstallPath",
        true,
    ) {
        steam_roots.push(PathBuf::from(path));
    }
    if let Some(path) = win_reg_read_string(
        win_reg::HKEY_CURRENT_USER,
        r"Software\Valve\Steam",
        "SteamPath",
        false,
    ) {
        steam_roots.push(PathBuf::from(path));
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        steam_roots.push(PathBuf::from(pf86).join("Steam"));
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        steam_roots.push(PathBuf::from(pf).join("Steam"));
    }

    steam_roots
}
#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn steam_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(target_os = "linux")]
fn discover_linux(catalog: &mut Catalog) {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);

    let steam_roots = steam_roots();
    for root in steam_roots {
        catalog.scan_steam_root(&root);
    }

    // Heroic + standalone Legendary roots
    let mut heroic_dirs = Vec::new();
    let mut legendary_dirs = Vec::new();
    if let Some(ref cfg) = xdg_config {
        heroic_dirs.push(cfg.join("heroic"));
        legendary_dirs.push(cfg.join("legendary"));
    }
    if let Some(ref h) = home {
        heroic_dirs.push(h.join(".config/heroic"));
        heroic_dirs.push(h.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"));
        legendary_dirs.push(h.join(".config/legendary"));
    }
    for dir in heroic_dirs {
        catalog.scan_heroic_dir(&dir);
    }
    for dir in legendary_dirs {
        catalog.scan_legendary_installed(&dir.join("installed.json"));
    }

    // Lutris config/games/*.yml
    let mut lutris_dirs = Vec::new();
    if let Some(ref cfg) = xdg_config {
        lutris_dirs.push(cfg.join("lutris/games"));
    }
    if let Some(ref h) = home {
        lutris_dirs.push(h.join(".config/lutris/games"));
        lutris_dirs.push(h.join(".var/app/net.lutris.Lutris/config/lutris/games"));
    }
    for dir in lutris_dirs {
        catalog.scan_lutris_games_dir(&dir);
    }
}

#[cfg(windows)]
fn discover_windows(catalog: &mut Catalog) {
    let steam_roots = steam_roots();
    for root in steam_roots {
        catalog.scan_steam_root(&root);
    }

    // 2. Epic Games
    if let Some(program_data) = std::env::var_os("ProgramData") {
        let manifests = PathBuf::from(program_data)
            .join("Epic")
            .join("EpicGamesLauncher")
            .join("Data")
            .join("Manifests");
        catalog.scan_epic_manifests(&manifests);
    }

    // 3. GOG (registry)
    for (title, dir, exe) in win_read_gog_registry_games() {
        let declared: Vec<&str> = if exe.is_empty() {
            Vec::new()
        } else {
            vec![exe.as_str()]
        };
        catalog.add_install("GOG", &title, Path::new(&dir), &declared);
    }

    // 4. Heroic (AppData\Roaming\heroic)
    if let Some(appdata) = std::env::var_os("APPDATA") {
        catalog.scan_heroic_dir(&PathBuf::from(appdata).join("heroic"));
    }

    // 5. Xbox (.GamingRoot on local drives)
    let drives = win_logical_drives();
    for bit in 0..26u32 {
        if (drives & (1 << bit)) != 0 {
            let letter = (b'A' + bit as u8) as char;
            let root = PathBuf::from(format!("{letter}:\\"));
            catalog.scan_xbox_drive(&root);
        }
    }
}

#[cfg(windows)]
mod win_reg {
    use std::ffi::c_void;

    pub(super) type Hkey = *mut c_void;

    pub(super) const HKEY_CURRENT_USER: Hkey = (-2147483647isize) as Hkey;
    pub(super) const HKEY_LOCAL_MACHINE: Hkey = (-2147483646isize) as Hkey;

    pub(super) const KEY_READ: u32 = 0x0002_0019;
    pub(super) const KEY_WOW64_32KEY: u32 = 0x0200;
    pub(super) const REG_SZ: u32 = 1;
    pub(super) const REG_EXPAND_SZ: u32 = 2;
    pub(super) const ERROR_SUCCESS: i32 = 0;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub(super) fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            result: *mut Hkey,
        ) -> i32;
        pub(super) fn RegQueryValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        pub(super) fn RegEnumKeyExW(
            hkey: Hkey,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            class: *mut u16,
            class_len: *mut u32,
            last_write_time: *mut c_void,
        ) -> i32;
        pub(super) fn RegCloseKey(hkey: Hkey) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub(super) fn GetLogicalDrives() -> u32;
    }

    pub(super) struct RegKey(pub(super) Hkey);

    impl Drop for RegKey {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    RegCloseKey(self.0);
                }
            }
        }
    }
}

#[cfg(windows)]
fn to_wide_nul(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn win_reg_open(root: win_reg::Hkey, subkey: &str, wow64_32: bool) -> Option<win_reg::RegKey> {
    let wide = to_wide_nul(subkey);
    let mut handle: win_reg::Hkey = std::ptr::null_mut();
    let sam = if wow64_32 {
        win_reg::KEY_READ | win_reg::KEY_WOW64_32KEY
    } else {
        win_reg::KEY_READ
    };
    let status = unsafe { win_reg::RegOpenKeyExW(root, wide.as_ptr(), 0, sam, &mut handle) };
    if status == win_reg::ERROR_SUCCESS && !handle.is_null() {
        Some(win_reg::RegKey(handle))
    } else {
        None
    }
}

#[cfg(windows)]
fn win_reg_query_string(key: &win_reg::RegKey, value_name: &str) -> Option<String> {
    const MAX_REG_BYTES: u32 = 32 * 1024;
    let wide_name = to_wide_nul(value_name);
    let mut reg_type: u32 = 0;
    let mut len: u32 = 0;
    let status = unsafe {
        win_reg::RegQueryValueExW(
            key.0,
            wide_name.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut len,
        )
    };
    if status != win_reg::ERROR_SUCCESS
        || (reg_type != win_reg::REG_SZ && reg_type != win_reg::REG_EXPAND_SZ)
        || len == 0
        || len > MAX_REG_BYTES
    {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let mut out_len = len;
    let status = unsafe {
        win_reg::RegQueryValueExW(
            key.0,
            wide_name.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr(),
            &mut out_len,
        )
    };
    if status != win_reg::ERROR_SUCCESS {
        return None;
    }
    let valid_bytes = (out_len as usize).min(buf.len());
    let units: Vec<u16> = buf[..valid_bytes]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16(&units).ok()
}

#[cfg(windows)]
fn win_reg_read_string(
    root: win_reg::Hkey,
    subkey: &str,
    value_name: &str,
    wow64_32: bool,
) -> Option<String> {
    let key = win_reg_open(root, subkey, wow64_32)?;
    win_reg_query_string(&key, value_name)
}

#[cfg(windows)]
fn win_read_gog_registry_games() -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let Some(games_key) =
        win_reg_open(win_reg::HKEY_LOCAL_MACHINE, r"SOFTWARE\GOG.com\Games", true)
    else {
        return results;
    };

    for index in 0..MAX_MANIFEST_FILES as u32 {
        let mut name_buf = [0u16; 256];
        let mut name_len = name_buf.len() as u32;
        let status = unsafe {
            win_reg::RegEnumKeyExW(
                games_key.0,
                index,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != win_reg::ERROR_SUCCESS {
            break;
        }
        let id = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let Some(subkey) = win_reg_open(games_key.0, &id, true) else {
            continue;
        };
        let parent = win_reg_query_string(&subkey, "dependsOn").unwrap_or_default();
        if !parent.is_empty() && parent != "0" && parent != id {
            continue;
        }
        let title = win_reg_query_string(&subkey, "gameName").unwrap_or_default();
        let dir = win_reg_query_string(&subkey, "path").unwrap_or_default();
        let exe = win_reg_query_string(&subkey, "exe").unwrap_or_default();
        if !title.is_empty() && !dir.is_empty() {
            results.push((title, dir, exe));
        }
    }
    results
}

#[cfg(windows)]
fn win_logical_drives() -> u32 {
    unsafe { win_reg::GetLogicalDrives() }
}

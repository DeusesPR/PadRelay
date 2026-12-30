//! Discover saved layouts only in Steam's controller directories. A listing
//! reads at most a small prefix of each VDF. Conversion happens on selection.
use super::shelf::newest_first;
use super::*;
use std::collections::VecDeque;

const MAX_LAYOUTS: usize = 512;
const MAX_DIRS: usize = 4096;
const MAX_ENTRIES: usize = 32_768;

pub fn steam_files() -> Vec<CopyFile> {
    gather(&games::steam_roots())
}

fn child_dirs(root: &Path) -> Vec<PathBuf> {
    if !regular_folder(root) {
        return Vec::new();
    }
    let Ok(dir) = fs::read_dir(root) else {
        return Vec::new();
    };
    dir.take(128)
        .flatten()
        .filter_map(|e| {
            let s = e.file_name();
            let id = s.to_str()?;
            if !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()) && regular_folder(&e.path())
            {
                Some(e.path())
            } else {
                None
            }
        })
        .collect()
}

fn resolved(path: &Path) -> std::io::Result<PathBuf> {
    // local_directory has already validated a Windows drive and every
    // ancestor. canonicalize would turn the result into a device namespace.
    #[cfg(windows)]
    {
        Ok(path.to_path_buf())
    }
    #[cfg(not(windows))]
    {
        path.canonicalize()
    }
}

fn gather(roots: &[PathBuf]) -> Vec<CopyFile> {
    let mut scan = Scanner::default();
    for root in roots.iter().filter(|r| games::local_directory(r)) {
        let Ok(root) = resolved(root) else {
            continue;
        };
        for user in child_dirs(&root.join("userdata")) {
            for path in [
                "241100/remote",
                "config/controller_configs",
                "config/controller_config",
            ] {
                scan.add(user.join(path));
            }
        }
        for library in games::steam_libraries(&root).into_iter().take(64) {
            if !games::local_directory(&library) {
                continue;
            }
            let Ok(library) = resolved(&library) else {
                continue;
            };
            let apps = library.join("steamapps");
            for user in child_dirs(&apps.join("common/Steam Controller Configs")) {
                scan.add(user.join("config"));
            }
            scan.apps.insert(apps);
        }
    }
    scan.collect()
}

#[derive(Default)]
struct Scanner {
    queue: VecDeque<(PathBuf, usize, Option<String>)>,
    roots: HashSet<PathBuf>,
    apps: HashSet<PathBuf>,
    titles: BTreeMap<String, String>,
}
impl Scanner {
    fn add(&mut self, path: PathBuf) {
        if self.roots.len() < MAX_DIRS && regular_folder(&path) && self.roots.insert(path.clone()) {
            self.queue.push_back((path, 0, None));
        }
    }
    fn identify(&mut self, id: &str) -> String {
        self.titles
            .entry(id.to_string())
            .or_insert_with(|| {
                for root in self.apps.iter().take(32) {
                    let Ok(buf) = read(&root.join(format!("appmanifest_{id}.acf")), 256 * 1024)
                    else {
                        continue;
                    };
                    let Ok(s) = std::str::from_utf8(&buf) else {
                        continue;
                    };
                    let kv = games::vdf::parse_vdf(s);
                    if let Some(app) = kv.get_ci("appstate")
                        && app.get_str_ci("appid") == Some(id)
                        && let Some(name) = app.get_str_ci("name")
                        && !name.trim().is_empty()
                    {
                        return name.trim().to_owned();
                    }
                }
                format!("Steam game {id}")
            })
            .clone()
    }
    fn collect(mut self) -> Vec<CopyFile> {
        let mut result = Vec::new();
        let mut scanned = 0;
        let mut pending = MAX_ENTRIES;
        while let Some((next, depth, app)) = self.queue.pop_front() {
            scanned += 1;
            if scanned > MAX_DIRS || pending == 0 || result.len() >= MAX_LAYOUTS {
                break;
            }
            let Ok(dir) = fs::read_dir(next) else {
                continue;
            };
            for entry in dir.take(pending).flatten() {
                pending -= 1;
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.is_dir()
                    && depth < 5
                    && self.queue.len() < MAX_DIRS
                    && regular_folder(&path)
                {
                    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    let game = if name.parse::<u32>().is_ok_and(|n| n != 0)
                        && name.bytes().all(|c| c.is_ascii_digit())
                    {
                        Some(name.to_owned())
                    } else {
                        app.clone()
                    };
                    self.queue.push_back((path, depth + 1, game));
                    continue;
                }
                if !meta.is_file()
                    || meta.len() > 4 * MIB
                    || !path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("vdf"))
                {
                    continue;
                }
                if let Some(title) = peek_title(&path) {
                    let detail = app
                        .as_deref()
                        .map_or_else(|| "Local Steam layout".into(), |id| self.identify(id));
                    result.push(CopyFile::at(path, title, detail, &meta));
                    if result.len() >= MAX_LAYOUTS {
                        break;
                    }
                }
            }
        }
        newest_first(&mut result);
        result
    }
}

fn peek_title(path: &Path) -> Option<String> {
    let mut data = Vec::new();
    platform::open_regular_read(path)
        .ok()?
        .take(8192)
        .read_to_end(&mut data)
        .ok()?;
    let raw = String::from_utf8_lossy(&data);
    if !raw.to_ascii_lowercase().contains("controller_mappings") {
        return None;
    }
    // Only the title is for display. Do not interpret a partial KeyValues tree
    // as a valid configuration or cache a partial conversion.
    fn title(text: &str) -> Option<String> {
        text.lines().find_map(|line| {
            let key = line.trim_start().strip_prefix("\"title\"")?.trim_start();
            let value = key.strip_prefix('"')?.split_once('"')?.0.trim();
            (!value.is_empty() && !value.starts_with('#')).then(|| value.to_owned())
        })
    }
    let header = raw
        .split_once("\"title\"")
        .map(|(_, tail)| tail.trim_start());
    let name = if header.is_some_and(|s| s.starts_with("\"#")) {
        raw.split_once("\"localization\"")
            .and_then(|(_, locales)| locales.split_once("\"english\""))
            .and_then(|(_, english)| title(english.split('}').next()?))
    } else {
        title(&raw)
    };
    name.or_else(|| Some(path.file_stem()?.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn favorite_source_shows_the_localized_layout_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("123.vdf");
        fs::write(
            &path,
            r##""controller_mappings"
{
    "title" "#Title"
    "actions" { "Default" { "title" "Action set" } }
    "localization"
    {
        "english"
        {
            "title" "Gamepad with Joystick Trackpad"
        }
    }
}"##,
        )
        .unwrap();
        assert_eq!(
            peek_title(&path).as_deref(),
            Some("Gamepad with Joystick Trackpad")
        );
    }

    #[test]
    fn only_controller_vdfs_are_listed_across_library_and_cloud_folders() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let vdf = r#""controller_mappings"
{
    "title" "Arcade night"
}"#;
        for name in [
            "userdata/2/241100/remote/controller_config/152",
            "steamapps/common/Steam Controller Configs/4/config/152",
        ] {
            let folder = base.join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("a.vdf"), vdf).unwrap();
            fs::write(folder.join("other.vdf"), "something else").unwrap();
        }
        fs::write(
            base.join("steamapps/appmanifest_152.acf"),
            r#""AppState" { "appid" "152" "name" "Acorn" }"#,
        )
        .unwrap();
        fs::write(base.join("unrelated.vdf"), vdf).unwrap();
        let files = gather(&[base.into(), base.into()]);
        assert_eq!(files.len(), 2);
        assert!(
            files
                .iter()
                .all(|f| f.title == "Arcade night" && f.detail == "Acorn")
        );
    }
}

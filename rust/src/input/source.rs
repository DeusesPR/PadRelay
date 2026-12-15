//! Controller access is a property of one relay process. Keep SDL's environment
//! local to that child, especially when the editor was launched from Steam.
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Source {
    #[default]
    Direct,
    Steam,
}

impl Source {
    pub fn launch() -> Self {
        let info = env::var_os("SteamVirtualGamepadInfo").map(PathBuf::from);
        let ids = ["SteamGameId", "SteamAppId"].map(|key| env::var(key).ok());
        Self::from_launch(info.as_deref(), ids.each_ref().map(|v| v.as_deref()))
    }

    // A running Steam client, a game id, or a cached controller file alone
    // must never take control of an ordinary desktop launch.
    fn from_launch(info: Option<&Path>, ids: [Option<&str>; 2]) -> Self {
        let has_id = ids.into_iter().flatten().any(|id| {
            id.bytes().all(|ch| ch.is_ascii_digit()) && id.parse::<u64>().is_ok_and(|i| i != 0)
        });
        if has_id && info.is_some_and(usable) {
            Self::Steam
        } else {
            Self::Direct
        }
    }

    pub fn configure(self, command: &mut Command) {
        self.configure_with(command, || {
            env::var_os("SteamVirtualGamepadInfo")
                .map(PathBuf::from)
                .filter(|p| usable(p))
                .or_else(|| {
                    crate::games::steam_roots()
                        .into_iter()
                        .map(|p| p.join("config").join("virtualgamepadinfo.txt"))
                        .find(|p| usable(p))
                })
        })
    }

    fn configure_with(self, command: &mut Command, info: impl FnOnce() -> Option<PathBuf>) {
        // SDL reads this particular filter with getenv, not SDL_GetHint.
        command.env_remove("SteamVirtualGamepadInfo");
        command.env(
            "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD",
            if self == Self::Steam { "1" } else { "0" },
        );
        if self == Self::Steam {
            command.arg("--steam-input");
            if let Some(path) = info() {
                command.env("SteamVirtualGamepadInfo", path);
            }
        }
    }
}

// A Steam launch can precede creation of the metadata file. Never send a
// special file, network location or relative path to SDL's file reader.
fn usable(path: &Path) -> bool {
    path.is_absolute()
        && path.parent().is_some_and(crate::games::local_directory)
        && match path.symlink_metadata() {
            Ok(meta) => meta.is_file() && meta.len() <= 1024 * 1024,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_steam_shortcut_with_both_launch_signals_selects_steam() {
        let dir = tempfile::tempdir().unwrap();
        let info = dir.path().join("virtualgamepadinfo.txt");
        let select = Source::from_launch;
        let id = Some("1234567");
        assert_eq!(select(None, [None, None]), Source::Direct);
        assert_eq!(select(None, [id, id]), Source::Direct);
        assert_eq!(select(Some(Path::new("info")), [id, id]), Source::Direct);
        assert_eq!(select(Some(dir.path()), [id, id]), Source::Direct);
        for invalid in [None, Some("0"), Some(""), Some("bad"), Some("+7")] {
            assert_eq!(select(Some(&info), [invalid, None]), Source::Direct);
            assert_eq!(select(Some(&info), [None, invalid]), Source::Direct);
        }
        // Steam may create the file just after it starts the shortcut.
        assert_eq!(select(Some(&info), [id, None]), Source::Steam);
        std::fs::write(&info, b"").unwrap();
        assert_eq!(select(Some(&info), [None, id]), Source::Steam);
        assert_eq!(select(Some(&info), [None, None]), Source::Direct);
    }

    #[test]
    fn child_environment_keeps_input_sources_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slot.txt");
        assert!(usable(&path));
        assert!(!usable(dir.path()));
        assert!(!usable(Path::new("local.txt")));
        let mut command = Command::new("unused");
        Source::Steam.configure_with(&mut command, || Some(path.clone()));
        let vars = command
            .get_envs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(
            vars[std::ffi::OsStr::new("SteamVirtualGamepadInfo")],
            Some(path.as_os_str())
        );
        assert_eq!(command.get_args().next().unwrap(), "--steam-input");
        let mut direct = Command::new("unused");
        Source::Direct.configure_with(&mut direct, || panic!("direct input must not scan Steam"));
        let vars = direct
            .get_envs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(vars[std::ffi::OsStr::new("SteamVirtualGamepadInfo")], None);
        assert_eq!(
            vars[std::ffi::OsStr::new("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD")].unwrap(),
            "0"
        );
        assert_eq!(direct.get_args().count(), 0);
    }
}

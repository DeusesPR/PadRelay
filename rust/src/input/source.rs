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
        let has_info =
            env::var_os("SteamVirtualGamepadInfo").is_some_and(|path| usable(Path::new(&path)));
        let id = ["SteamGameId", "SteamAppId"].into_iter().any(|name| {
            env::var(name)
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|i| i != 0)
        });
        if has_info && id {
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

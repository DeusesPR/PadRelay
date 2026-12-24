//! SDL's hints belong to the process doing the discovery. Set them only on
//! the game, before SDL starts, never on the editor, the relay or the desktop.
use crate::{games, input::TRITON_DEVICE_LIST, layout::platform, profiles};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
};

const PLAY_LOCK: &str = "direct-play.lock";
const GAMEPADS: &str = "SDL_GAMECONTROLLER_IGNORE_DEVICES";
const HID: &str = "SDL_HIDAPI_IGNORE_DEVICES";

// A persistent launcher option must be harmless when PadRelay is off or Steam
// Input has the controller. The relay takes the lock when it first plays and
// keeps it while PadRelay is in front, because a game can start behind it.
// The OS releases the lock when the relay closes, even on a crash.
pub(crate) fn mark_playing() -> Option<File> {
    mark(&profiles::root().ok()?)
}

fn mark(dir: &Path) -> Option<File> {
    fs::create_dir_all(dir).ok()?;
    if !profiles::regular_folder(dir) {
        return None;
    }
    let path = dir.join(PLAY_LOCK);
    let file = match File::create_new(&path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            platform::open_regular_read(&path).ok()?
        }
        Err(_) => return None,
    };
    file.try_lock().ok()?;
    Some(file)
}

fn playing(dir: &Path) -> bool {
    profiles::regular_folder(dir)
        && platform::open_regular_read(&dir.join(PLAY_LOCK))
            .is_ok_and(|file| matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock)))
}

fn filtered(key: &str, previous: Option<OsString>) -> OsString {
    let mut result = previous.unwrap_or_default();
    // @file is the entire value for SDL's gamepad filter. Appending to it
    // would change the filename. HIDAPI still excludes the four source IDs,
    // including when a gamepad allowlist takes precedence over the denylist.
    if key == GAMEPADS && result.as_encoded_bytes().starts_with(b"@") {
        return result;
    }
    for id in TRITON_DEVICE_LIST.to_str().unwrap().split(',') {
        if result.to_str().is_some_and(|s| {
            s.split(',')
                .any(|entry| entry.trim().eq_ignore_ascii_case(id))
        }) {
            continue;
        }
        if !result.is_empty() && !result.as_encoded_bytes().ends_with(b",") {
            result.push(",");
        }
        result.push(id);
    }
    result
}

fn protect(game: &mut Command) {
    for key in [GAMEPADS, HID] {
        game.env(key, filtered(key, env::var_os(key)));
    }
}

/// Build the command for a local executable explicitly picked for this launch.
/// Saved game associations and imported layouts never supply a launch command.
pub fn selected(path: &Path) -> Result<Command, String> {
    let dir = path.parent().ok_or("Choose a local game executable.")?;
    if !games::local_directory(dir) || !games::valid_executable(path) {
        return Err("Choose a local game executable.".into());
    }
    #[cfg(unix)]
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("Use the Steam launch option for a Windows game on Linux.".into());
    }
    let mut game = Command::new(path);
    game.current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    protect(&mut game);
    Ok(game)
}

/// Steam replaces %command% with its own executable and arguments.
pub fn steam_option() -> Result<String, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    option_for(&exe).ok_or_else(|| "This app path can't be used in Steam launch options.".into())
}

fn option_for(exe: &Path) -> Option<String> {
    let path = exe.to_str()?;
    if !exe.is_absolute() || path.contains(['%', '"']) || path.chars().any(char::is_control) {
        return None;
    }
    #[cfg(unix)]
    let path = path
        .replace('\\', "\\\\")
        .replace('$', "\\$")
        .replace('`', "\\`");
    Some(format!("\"{path}\" launch -- %command%"))
}

pub(crate) fn run(mut args: impl Iterator<Item = OsString>) -> Result<i32, String> {
    let usage = "Use launch -- PROGRAM [ARG ...].";
    if args.next().as_deref() != Some("--".as_ref()) {
        return Err(usage.into());
    }
    let program = args.next().filter(|s| !s.is_empty()).ok_or(usage)?;
    #[cfg(windows)]
    if !Path::new(&program)
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err("Choose a game .exe file.".into());
    }
    let mut game = Command::new(program);
    game.args(args);
    if profiles::root().is_ok_and(|dir| playing(&dir)) {
        protect(&mut game);
    }

    // Preserve the launcher's working directory, streams and process lifetime.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(format!("Couldn't start the game. {}", game.exec()))
    }
    #[cfg(not(unix))]
    game.status()
        .map(|status| status.code().unwrap_or(1))
        .map_err(|e| format!("Couldn't start the game. {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_is_the_live_relay_in_this_settings_directory() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("player");
        assert!(!playing(&dir));
        assert!(!dir.exists());
        for _ in 0..2 {
            let session = mark(&dir).unwrap();
            assert!(playing(&dir));
            assert!(!playing(temp.path()));
            drop(session);
            assert!(!playing(&dir));
        }
        let lock = dir.join(PLAY_LOCK);
        assert_eq!(fs::metadata(&lock).unwrap().len(), 0);
        fs::hard_link(&lock, dir.join("alias")).unwrap();
        assert!(mark(&dir).is_none());
        assert!(!playing(&dir));
    }

    #[test]
    fn keep_existing_filters_and_never_turn_an_sdl_filename_into_a_list() {
        let ids = TRITON_DEVICE_LIST.to_str().unwrap();
        for key in [GAMEPADS, HID] {
            let old = "0x1234/0xabcd,0x28DE/0x1302,";
            let result = filtered(key, Some(old.into()));
            let text = result.to_str().unwrap();
            assert!(text.starts_with(old));
            assert_eq!(text.split(',').count(), 5);
            assert_eq!(filtered(key, Some(result.clone())), result);
            assert_eq!(filtered(key, None), ids);
            assert_eq!(filtered(key, Some(OsString::new())), ids);
        }
        let file = "@a file with spaces.txt";
        assert_eq!(filtered(GAMEPADS, Some(file.into())), file);
    }

    #[test]
    fn only_explicit_native_game_files_can_be_started_from_the_editor() {
        let temp = tempfile::tempdir().unwrap();
        assert!(selected(temp.path()).is_err());
        assert!(selected(Path::new("local.exe")).is_err());
        let path = temp.path().join("Missing game.exe");
        assert!(selected(&path).is_err());
        #[cfg(unix)]
        {
            File::create(&path).unwrap();
            assert!(selected(&path).is_err());
        }
        let game = env::current_exe().unwrap();
        let command = selected(&game).unwrap();
        assert_eq!(command.get_program(), game);
        assert_eq!(command.get_current_dir(), game.parent());
        assert_eq!(command.get_args().count(), 0);
        for key in [GAMEPADS, HID] {
            assert!(command.get_envs().any(|(k, _)| k == key));
        }
    }

    #[test]
    fn steam_uses_a_quoted_path_and_exactly_one_command_placeholder() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("Pad Relay Ω.exe");
        assert_eq!(
            option_for(&file).unwrap(),
            format!("\"{}\" launch -- %command%", file.display())
        );
        for name in ["bad\npath", "second%command%", "quote\""] {
            assert!(option_for(&temp.path().join(name)).is_none());
        }
        assert!(option_for(Path::new("relative")).is_none());
    }
}

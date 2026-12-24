//! Keep the window to open independent of how the relay receives controls.
use std::{ffi::OsString, path::PathBuf};

#[derive(Default, Debug, Eq, PartialEq)]
pub enum Target {
    #[default]
    Editor,
    Play,
    Profile(usize),
    Review(PathBuf),
    Sound(PathBuf),
    Terminal,
    Relay,
}

#[derive(Default, Debug, Eq, PartialEq)]
pub enum Access {
    #[default]
    Detect,
    Offline,
    Steam,
}

#[derive(Default, Debug, Eq, PartialEq)]
pub struct Launch {
    pub target: Target,
    pub access: Access,
    /// Setup reopened PadRelay after an update. The editor it replaced may
    /// still be shutting down, so this launch waits to take over.
    pub after_update: bool,
}

pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Launch, &'static str> {
    let mut launch = Launch::default();
    while let Some(arg) = args.next() {
        let first = launch == Launch::default();
        let start = launch.target == Target::Editor;
        match arg.to_str() {
            Some("--relay") if first => {
                launch.target = Target::Relay;
                break; // The relay validates its own arguments.
            }
            Some("--offline") if launch.access == Access::Detect => launch.access = Access::Offline,
            Some("--steam-input") if launch.access == Access::Detect => {
                launch.access = Access::Steam
            }
            Some("--play") if start => launch.target = Target::Play,
            Some("--after-update") if first => launch.after_update = true,
            Some("--edit-profile") if start => {
                let number = args
                    .next()
                    .and_then(|v| v.to_str()?.parse().ok())
                    .ok_or("Choose the number of a saved game.")?;
                launch.target = Target::Profile(number);
            }
            Some(option @ ("--review-layout" | "--review-sound")) if start => {
                let file = args
                    .next()
                    .filter(|v| !v.is_empty() && !v.as_encoded_bytes().starts_with(b"--"))
                    .ok_or("Choose a file to review.")?;
                launch.target = if option == "--review-sound" {
                    Target::Sound(file.into())
                } else {
                    Target::Review(file.into())
                };
            }
            _ if first => {
                launch.target = Target::Terminal;
                break; // Keep subcommand flags with their original command.
            }
            _ => return Err("PadRelay does not know this option, or it does not fit the others."),
        }
    }
    if launch.target == Target::Play && launch.access == Access::Offline {
        return Err("Playing requires controller access. Remove --offline to play.");
    }
    Ok(launch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(line: &str) -> Result<Launch, &'static str> {
        parse(line.split_whitespace().map(OsString::from))
    }

    #[test]
    fn only_setup_reopening_the_editor_waits_for_the_old_one() {
        let reopened = options("--after-update").unwrap();
        assert!(reopened.after_update);
        assert_eq!(reopened.target, Target::Editor);
        assert!(!options("").unwrap().after_update);
        assert!(!options("--play").unwrap().after_update);
        // Never a terminal flag: a command keeps its own arguments.
        assert_eq!(
            options("run --after-update").unwrap().target,
            Target::Terminal
        );
        let setup = include_str!("../packaging/windows/PadRelay-Next.iss");
        assert!(setup.contains("Parameters: \"--after-update\"; WorkingDir: \"{app}\"; Flags: nowait skipifnotsilent; Check: RelaunchAfterUpdate"));
        assert!(setup.contains("'PadRelay-Next.exe', '--after-update', UpgradeDir"));
        assert!(setup.contains("Parameters: \"--after-update\"; WorkingDir: \"{app}\"; Flags: nowait skipifsilent; Check: ReopenForOldUpdater"));
    }

    #[test]
    fn steam_shortcuts_can_play_immediately_in_either_order() {
        assert_eq!(options(""), Ok(Launch::default()));
        assert_eq!(options("--play").unwrap().access, Access::Detect);
        for line in ["--steam-input --play", "--play --steam-input"] {
            assert_eq!(
                options(line),
                Ok(Launch {
                    target: Target::Play,
                    access: Access::Steam,
                    ..Launch::default()
                })
            );
        }
    }

    #[test]
    fn keep_file_and_profile_handoffs_separate_from_command_flags() {
        assert_eq!(
            parse(
                ["--review-sound", "a sound.mp3", "--offline"]
                    .into_iter()
                    .map(OsString::from)
            ),
            Ok(Launch {
                target: Target::Sound("a sound.mp3".into()),
                access: Access::Offline,
                ..Launch::default()
            })
        );
        let layout = parse(
            ["--review-layout", "Travel copy.json", "--offline"]
                .map(OsString::from)
                .into_iter(),
        );
        assert_eq!(
            layout,
            Ok(Launch {
                target: Target::Review("Travel copy.json".into()),
                access: Access::Offline,
                ..Launch::default()
            })
        );
        assert_eq!(
            options("--steam-input --edit-profile 2").unwrap().target,
            Target::Profile(2)
        );
        assert_eq!(
            options("--relay --steam-input").unwrap().target,
            Target::Relay
        );
        assert_eq!(
            options("preview --offline").unwrap().target,
            Target::Terminal
        );
    }

    #[test]
    fn invalid_or_mixed_access_never_opens_a_live_session() {
        for line in [
            "--play --offline",
            "--offline --play",
            "--steam-input --offline",
            "--offline --steam-input",
            "--play unexpected",
            "--play --steam-inpu",
            "--play --play",
            "--play --review-layout path",
            "--review-layout --offline",
            "--review-sound --play",
            "--review-sound track.mp3 --play",
            "--review-sound track.mp3 --review-layout layout.json",
            "--edit-profile",
            "--edit-profile bad",
            "--edit-profile 2 --play",
            "--review-layout x --edit-profile 0",
            "--offline --relay",
            "--offline --offline",
            "--steam-input --steam-input",
        ] {
            assert!(options(line).is_err(), "{line}");
        }
    }
}

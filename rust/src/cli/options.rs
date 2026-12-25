use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub(super) struct Args {
    pub verb: String,
    pub words: Vec<String>,
    flags: BTreeMap<String, String>,
}

impl Args {
    pub fn parse(mut words: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut verb = words.next().unwrap_or_else(|| "help".into());
        match verb.as_str() {
            "-h" | "--help" => verb = "help".into(),
            "-V" | "--version" => verb = "version".into(),
            _ => {}
        }
        // A flag that is meaningful for one command must not silently do
        // nothing for another, especially --offline, --profile and --game.
        let implicit_run = matches!(
            verb.as_str(),
            "--profile" | "--max-players" | "--no-watch" | "-v" | "--verbose"
        );
        let first = implicit_run.then(|| std::mem::replace(&mut verb, "run".into()));
        let mut words = first.into_iter().chain(words);
        let (arity, params, switches) = match verb.as_str() {
            "help" | "version" | "profiles" | "controls" => (0, "", ""),
            "devices" => (0, "", "steam-input"),
            "doctor" | "show" | "reset" | "configure" => (0, "profile game", ""),
            "map" => (2, "profile game set mode rate delay also", ""),
            "axis" => (
                1,
                "profile game set target deadzone sensitivity curve invert-x invert-y soft threshold activation response",
                "",
            ),
            "switch" => (2, "profile game second hold-ms", "toggle"),
            "rumble" => (1, "profile game", ""),
            "simulate" => (0, "profile game script", ""),
            "preview" => (0, "profile game", "offline steam-input"),
            "run" => (
                0,
                "profile game max-players",
                "verbose no-watch steam-input stdio",
            ),
            "validate" => (1, "", ""),
            "sign-in" | "wake" => (1, "", ""),
            "export" => (1, "profile game", "sounds earlier"),
            "import" => (1, "game index", "apply sounds accept-warnings changes"),
            "preset" => (1, "profile game", "apply"),
            _ => {
                return Err(format!(
                    "Unknown command '{verb}'. Use help to list commands."
                ));
            }
        };
        let mut args = Self {
            verb,
            ..Self::default()
        };
        while let Some(mut word) = words.next() {
            if word == "-v" && args.verb == "run" {
                word = "--verbose".to_string();
            }
            if word == "--help" || word == "-h" {
                return Ok(Self {
                    verb: "help".into(),
                    ..Self::default()
                });
            }
            if word == "--" {
                args.words.extend(words);
                break;
            }
            let Some(key) = word.strip_prefix("--") else {
                args.words.push(word);
                continue;
            };
            let value = if switches.split_whitespace().any(|k| k == key) {
                String::new()
            } else if params.split_whitespace().any(|k| k == key) {
                words
                    .next()
                    .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| format!("--{key} needs a value."))?
            } else {
                return Err(format!("Unknown option for {}: {word}", args.verb));
            };
            if args.flags.insert(key.to_owned(), value).is_some() {
                return Err(format!("Use --{key} only once."));
            }
        }
        if args.words.len() != arity {
            return Err(format!(
                "{} expects {arity} positional arguments. Check help for examples.",
                args.verb
            ));
        }
        if args.has("profile") && args.has("game") {
            return Err("Choose a layout file or a saved game, one at a time.".into());
        }
        if args.has("changes") && args.has("apply") {
            return Err("Review changes first. Use --apply separately to save.".into());
        }
        if args.has("offline") && args.has("steam-input") {
            return Err("An offline preview cannot read Steam Input.".into());
        }
        Ok(args)
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.flags.get(key).map(String::as_str)
    }
    pub fn has(&self, key: &str) -> bool {
        self.flags.contains_key(key)
    }
    pub fn number<T: std::str::FromStr>(&self, key: &str, default: T) -> Result<T, String> {
        self.get(key).map_or(Ok(default), |v| {
            v.parse()
                .map_err(|_| format!("Invalid number for --{key}."))
        })
    }
    pub fn boolean(&self, key: &str, default: bool) -> Result<bool, String> {
        match self.get(key).map(str::to_ascii_lowercase).as_deref() {
            None => Ok(default),
            Some("on" | "true" | "1" | "yes") => Ok(true),
            Some("off" | "false" | "0" | "no") => Ok(false),
            _ => Err(format!("Use on or off for --{key}.")),
        }
    }
    pub fn has_axis_edits(&self) -> bool {
        self.flags
            .keys()
            .any(|k| !matches!(k.as_str(), "game" | "profile" | "set"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_must_not_ignore_options_or_default_to_writing_another_profile() {
        let parse = |s: &str| Args::parse(s.split_whitespace().map(String::from));
        for bad in [
            "map a b --ret 12",
            "map a b --profile",
            "run --offline",
            "preview --steam-input --offline",
            "reset --profile A --profile B",
            "reset --profile A --game B",
            "reset --game --help",
            "rumble 30 80",
            "show --apply",
            "import --apply",
            "sign-in",
            "sign-in enable --offline",
            "sign-in a b",
            "wake",
            "wake enable HID",
            "wake enable --device keyboard",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(parse("map a b --help").unwrap().verb, "help");
        assert_eq!(
            parse("map a b --profile A").unwrap().get("profile"),
            Some("A")
        );
    }
}

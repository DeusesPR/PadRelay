//! Supervise the same controller service used by the editor. A named file
//! gets a private, short-lived settings root. It never replaces saved games.
use super::{document::Document, interrupt, options::Args, preview};
use crate::{
    games::{Matching, Players},
    input::Source,
    profiles::{self, Library, Store},
    relay::{Notice, Request, SLOTS, client::Client},
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

struct Settings {
    path: PathBuf,
    temporary: Option<tempfile::TempDir>,
    stage: Option<Store>,
    book: Library,
    players: Players,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let stat = fs::symlink_metadata(path).ok()?;
    Some((stat.modified().ok()?, stat.len()))
}

impl Settings {
    fn new(a: &Args) -> Result<Self, String> {
        let (path, temporary, stage) = if let Some(file) = a.get("profile") {
            let temp = tempfile::Builder::new()
                .prefix("padrelay-session-")
                .tempdir()
                .map_err(|e| e.to_string())?;
            let stage = Store::open(&temp.path().join("PadRelay-Next"))?;
            (PathBuf::from(file), Some(temp), Some(stage))
        } else {
            (profiles::root()?.join("preferences.json"), None, None)
        };
        Ok(Self {
            path,
            temporary,
            stage,
            book: Library::default(),
            players: Players::default(),
        })
    }

    /// Only a whole, validated revision may replace a running layout. With a
    /// watched external file, a new desktop mapping requires a manual reload.
    fn prepare(
        &mut self,
        a: &Args,
        initial: bool,
        manual: bool,
    ) -> Result<Option<Request>, String> {
        if !initial && !self.path.is_file() {
            return Err("The profile is no longer available.".into());
        }
        let doc = Document::open(a, false)?;
        let mut book = doc.library;
        if self.stage.is_some() {
            if !initial
                && !manual
                && doc.layout.uses_desktop()
                && doc.layout != self.book.default.layout
            {
                return Err(
                    "The file has keyboard or mouse mappings. Review it before a manual reload."
                        .into(),
                );
            }
            book.default.layout = doc.layout;
        }
        if !initial && book == self.book {
            return Ok(None);
        }
        let revision = if let Some(stage) = &mut self.stage {
            stage.save(&book)?;
            stage.revision()
        } else {
            doc.store.revision()
        };
        if a.has("game") || self.stage.is_some() {
            self.players.pinned = [Some(doc.index); SLOTS];
        } else {
            self.players.rebind(&self.book, &book);
            self.players.matcher = Matching::start(&book, self.players.automatic);
        }
        self.book = book;
        let choices = self.players.resolve();
        if self
            .book
            .profile(choices[0])
            .is_some_and(|p| p.layout.uses_desktop())
        {
            eprintln!("This profile can send keyboard or mouse input.");
        }
        Ok(Some(Request::Play(choices, revision)))
    }
}

fn status(controlled: bool, value: serde_json::Value) -> Result<(), String> {
    if controlled {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{value}")
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn run(a: &Args) -> Result<String, String> {
    let limit: usize = a.number("max-players", SLOTS)?;
    if !(1..=SLOTS).contains(&limit) {
        return Err("Choose 1 to 4 players with --max-players.".into());
    }
    let verbose = a.has("verbose");
    let controlled = a.has("stdio");
    let source = preview::source(a);
    let mut settings = Settings::new(a)?;
    let mut version = stamp(&settings.path);
    let start = settings
        .prepare(a, true, false)?
        .ok_or("No profile was selected.")?;
    let owner = preview::claim()?;
    interrupt::install()?;
    let mut client = Client::launch(source, settings.temporary.as_ref().map(|d| d.path()), limit)?;
    client.send(start)?;
    if controlled {
        interrupt::commands();
    }
    let mut next_check = Instant::now() + Duration::from_secs(1);
    let mut ready = false;
    let mut pads = [None; SLOTS];
    let mut handoff = None;
    let mut last_big_picture: Option<Instant> = None;
    while !interrupt::quit() {
        let inbox = client.read();
        for notice in inbox.events {
            match notice {
                Notice::Error(e) => return Err(e),
                Notice::Warning(w) => eprintln!("PadRelay: {w}"),
                Notice::OpenBigPicture => {
                    let now = Instant::now();
                    if last_big_picture.is_none_or(|t| {
                        now.saturating_duration_since(t) >= Duration::from_millis(1500)
                    }) {
                        last_big_picture = Some(now);
                        let opened = crate::desktop::open_steam_big_picture();
                        if verbose {
                            eprintln!(
                                "{}",
                                if opened {
                                    "Opening Steam Big Picture Mode."
                                } else {
                                    "Could not open Steam Big Picture Mode. Make sure Steam is installed."
                                }
                            );
                        }
                        if controlled {
                            status(
                                controlled,
                                serde_json::json!({"event":"big-picture","opened":opened}),
                            )?;
                        }
                    }
                }
                Notice::Started => {
                    let event = if ready { "reloaded" } else { "started" };
                    if !ready {
                        eprintln!("PadRelay is running. Press Ctrl+C to stop.");
                    } else if verbose {
                        eprintln!("Updated controls.");
                    }
                    status(controlled, serde_json::json!({"event":event}))?;
                    ready = true;
                }
                Notice::Editing {
                    player: Some(slot),
                    profile,
                    ..
                } => {
                    status(
                        controlled,
                        serde_json::json!({"event":"editor", "player":slot + 1}),
                    )?;
                    handoff = Some(profile);
                }
                Notice::Set {
                    player,
                    profile,
                    layer,
                    ..
                } if verbose || controlled => {
                    if let Some(data) = settings.book.profile(profile)
                        && let Some(name) = data.layout.names().get(layer)
                    {
                        if verbose {
                            eprintln!("Pad {} · {name}", player + 1);
                        }
                        status(
                            controlled,
                            serde_json::json!({"event":"set","player":player+1,"set":name}),
                        )?;
                    }
                }
                _ => {}
            }
        }
        if inbox.stopped {
            return Err("The controller service closed unexpectedly.".into());
        }
        if let Some(s) = inbox.latest
            && s.ids != pads
        {
            if verbose {
                for (slot, old) in pads.into_iter().enumerate() {
                    if old != s.ids[slot] {
                        let label = if s.ids[slot].is_some() {
                            s.devices[slot].connection()
                        } else {
                            "Disconnected"
                        };
                        eprintln!("Pad {} · {label}", slot + 1);
                    }
                }
            }
            pads = s.ids;
            status(
                controlled,
                serde_json::json!({"event":"players","connected":pads.map(|p|p.is_some())}),
            )?;
        }
        if owner.quit_requested() {
            // Setup is replacing PadRelay's files. Stop like Ctrl+C: shut the
            // devices down below and never reopen the editor.
            eprintln!("PadRelay Setup asked PadRelay to quit for an update.");
            handoff = None;
            break;
        }
        if owner.requested() {
            handoff = Some(settings.players.resolve()[0]);
        }
        if handoff.is_some() {
            break;
        }
        let manual = interrupt::reload();
        if manual || (!a.has("no-watch") && Instant::now() >= next_check) {
            next_check = Instant::now() + Duration::from_secs(1);
            let current = stamp(&settings.path);
            if manual || version != current {
                version = current;
                match settings.prepare(a, false, manual) {
                    Ok(Some(request)) => client.send(request)?,
                    Ok(None) => status(controlled, serde_json::json!({"event":"unchanged"}))?,
                    Err(e) => {
                        eprintln!("Kept the current controls. {e}");
                        status(controlled, serde_json::json!({"event":"rejected"}))?;
                    }
                }
            }
        }
        if let Some(n) = settings.players.matcher.as_ref().and_then(Matching::latest) {
            settings.players.automatic = n;
            client.send(Request::Switch(settings.players.resolve()))?;
            if verbose {
                eprintln!("Active profile · {}", settings.book.title(n));
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    // Shut the devices down before giving another process the single-instance
    // lock. Never start a graphical desktop on a headless service's behalf.
    drop(client);
    drop(owner);
    if let Some(profile) = handoff
        && !controlled
    {
        open_editor(source, profile, a.get("profile"))?;
    }
    Ok(String::new())
}

fn open_editor(source: Source, index: usize, file: Option<&str>) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let app = {
        use std::os::windows::fs::MetadataExt;
        let path = current.with_file_name("PadRelay-Next.exe");
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.file_attributes() & 0x400 == 0)
        {
            return Err("Open the PadRelay desktop editor to edit your controls.".into());
        }
        path
    };
    #[cfg(not(windows))]
    let app = {
        if !cfg!(feature = "editor")
            || current.file_stem().is_some_and(|n| n == "padrelay-cli")
            || (std::env::var_os("DISPLAY").is_none()
                && std::env::var_os("WAYLAND_DISPLAY").is_none())
        {
            return Err("Open the PadRelay desktop editor to edit your controls.".into());
        }
        current
    };
    let mut command = Command::new(app);
    if let Some(path) = file {
        command
            .arg("--review-layout")
            .arg(std::path::absolute(path).map_err(|e| e.to_string())?);
    } else {
        command.arg("--edit-profile").arg(index.to_string());
    }
    source.configure(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open the editor. {e}"))
}

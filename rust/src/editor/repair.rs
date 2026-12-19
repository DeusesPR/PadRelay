//! Run PadRelay's own Setup again to add the USB/IP driver or remove
//! PadRelay Legacy: the two things a quiet update leaves alone. PadRelay
//! downloads the Setup of its own version and checks it like an update.
//! Setup asks only that question, Windows asks for permission before a
//! driver installs, and PadRelay reopens when Setup closes.
use super::{App, Editor};
use padrelay::health::Fix;
use padrelay::updates::{Downloaded, Package, Transfer};
use slint::ComponentHandle;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Asked once: the answer (or Setup's Keep) is remembered here, beside the
/// profiles. PadRelay Setup writes the same file when Keep is chosen.
const LEGACY_ASKED: &str = "legacy-question.seen";

#[derive(Default)]
pub(super) struct Repair {
    task: Option<(Fix, Stage)>,
    /// A verified Setup that could not open yet (playing, unsaved edits).
    ready: Option<(Fix, Downloaded)>,
    /// When the editor window was first seen on screen this session, and
    /// whether the Legacy question was already considered.
    shown: Option<Instant>,
    asked: bool,
}

enum Stage {
    Finding(Receiver<Result<Package, String>>),
    Saving(Transfer),
    Checking(Transfer),
}

pub(super) fn key(fix: Fix) -> &'static str {
    match fix {
        Fix::Driver => "driver",
        Fix::Legacy => "legacy",
        Fix::SigninUpdate => "signin-update",
        Fix::SigninStart => "signin-start",
    }
}

impl Editor {
    /// Sign-in repairs keep PadRelay open. Only Setup needs the editor to close.
    pub(super) fn fix_command(&mut self, w: &App, fix: Fix) -> Result<(), String> {
        if self.repair.task.is_some() {
            return Ok(());
        }
        let (title, text) = match fix {
            Fix::Driver => (
                "Install the virtual controller driver",
                "Games need the usbip-win2 driver to see your controller as an Xbox gamepad.\n\nPadRelay downloads its Setup from GitHub and checks it. Setup installs the driver after Windows asks for permission. PadRelay closes while Setup runs and reopens when it is done.\n\nContinue?",
            ),
            Fix::Legacy => (
                "Remove PadRelay Legacy",
                "PadRelay downloads its Setup from GitHub and checks it. Setup removes PadRelay Legacy and keeps your Legacy profiles and the usbip-win2 driver. PadRelay closes while Setup runs and reopens when it is done.\n\nContinue?",
            ),
            Fix::SigninUpdate | Fix::SigninStart => {
                return self.version.start_signin_change(w, true);
            }
        };
        self.can_fix(w)?;
        if !super::confirm(title, text) {
            return Ok(());
        }
        self.start_fix(w, fix)
    }

    fn can_fix(&self, w: &App) -> Result<(), String> {
        if !cfg!(windows) {
            return Err("PadRelay Setup runs on Windows only.".into());
        }
        if self.shell.offline {
            return Err("Setup changes are unavailable in offline preview.".into());
        }
        if w.get_playing() {
            return Err("Stop playing first. PadRelay closes while Setup runs.".into());
        }
        if self.book.dirty() {
            return Err("Save or undo your edits first. PadRelay closes while Setup runs.".into());
        }
        if self.opening || w.get_creating() || w.get_ask_resume() {
            return Err("Finish what you are doing first, then try again.".into());
        }
        Ok(())
    }

    fn start_fix(&mut self, w: &App, fix: Fix) -> Result<(), String> {
        if let Some((saved, ready)) = self.repair.ready.take()
            && saved == fix
            && let Ok(transfer) = ready.recheck()
        {
            self.repair.task = Some((fix, Stage::Checking(transfer)));
            self.show_fix(w);
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("padrelay-own-setup".into())
            .spawn(move || {
                #[cfg(windows)]
                let found = padrelay::updates::own_setup();
                #[cfg(not(windows))]
                let found = Err("PadRelay Setup runs on Windows only.".to_owned());
                let _ = tx.send(found);
            })
            .map_err(|_| "Could not start the Setup download.".to_owned())?;
        self.repair.task = Some((fix, Stage::Finding(rx)));
        self.show_fix(w);
        Ok(())
    }

    fn show_fix(&self, w: &App) {
        match &self.repair.task {
            None => {
                w.set_fixing("".into());
                w.set_fix_progress(-1);
            }
            Some((fix, stage)) => {
                w.set_fixing(key(*fix).into());
                let percent = match stage {
                    Stage::Finding(_) => -1,
                    Stage::Saving(t) => t.percent() as i32,
                    Stage::Checking(_) => 100,
                };
                w.set_fix_progress(percent);
                w.set_hint(
                    match stage {
                        Stage::Finding(_) => "Finding PadRelay Setup on GitHub…".to_owned(),
                        Stage::Saving(_) => format!("Downloading PadRelay Setup… {percent}%"),
                        Stage::Checking(_) => "Checking PadRelay Setup…".to_owned(),
                    }
                    .into(),
                );
            }
        }
    }

    fn fail_fix(&mut self, w: &App, message: String) {
        self.repair.task = None;
        self.show_fix(w);
        w.set_hint(message.into());
    }

    pub(super) fn repair_tick(&mut self, w: &App) {
        self.legacy_question(w);
        let Some((fix, stage)) = self.repair.task.as_mut() else {
            return;
        };
        let fix = *fix;
        // Like an update download, leaving the page cancels: Setup never
        // opens behind the player's back.
        if w.get_page() != "health" {
            self.repair.task = None;
            self.show_fix(w);
            return;
        }
        let next = match stage {
            Stage::Finding(rx) => match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("Could not find PadRelay Setup.".into()),
                Ok(found) => found.and_then(|package| {
                    let folder = self.version.new_folder(package.sha256())?;
                    package.download(&folder).map(Stage::Saving)
                }),
            },
            Stage::Saving(transfer) => match transfer.poll() {
                None => {
                    if transfer.percent() as i32 != w.get_fix_progress() {
                        self.show_fix(w);
                    }
                    return;
                }
                Some(saved) => saved.and_then(|saved| saved.recheck().map(Stage::Checking)),
            },
            Stage::Checking(transfer) => match transfer.poll() {
                None => return,
                Some(Ok(checked)) => {
                    self.repair.task = None;
                    self.show_fix(w);
                    self.open_fix(w, fix, checked);
                    return;
                }
                Some(Err(e)) => Err(e),
            },
        };
        match next {
            Ok(stage) => {
                self.repair.task = Some((fix, stage));
                self.show_fix(w);
            }
            Err(e) => self.fail_fix(w, e),
        }
    }

    fn open_fix(&mut self, w: &App, fix: Fix, checked: Downloaded) {
        if let Err(e) = self.can_fix(w) {
            let action = match fix {
                Fix::Driver => "Install driver",
                Fix::Legacy => "Remove Legacy",
                Fix::SigninUpdate => "Update service",
                Fix::SigninStart => "Start service",
            };
            w.set_hint(format!("{e} Then choose {action} again.").into());
            self.repair.ready = Some((fix, checked));
            return;
        }
        let Some(path) = checked.checked_path().map(std::path::Path::to_path_buf) else {
            w.set_hint("Check PadRelay Setup again.".into());
            return;
        };
        #[cfg(windows)]
        {
            use super::version::{
                open_windows_setup, record_attempt, setup_change_args, setup_log,
            };
            self.release_for_setup(w);
            let log = setup_log(&path);
            let attempt = self.version.attempt();
            let change = key(fix);
            record_attempt(
                &attempt,
                env!("CARGO_PKG_VERSION"),
                log.as_deref(),
                Some(change),
            );
            match open_windows_setup(&path, &setup_change_args(change, log.as_deref())) {
                Ok(()) => {
                    // The checked file stays locked until Setup has it.
                    drop(checked);
                    let _ = slint::quit_event_loop();
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&attempt);
                    self.reconnect_input(w);
                    w.set_hint(e.into());
                }
            }
        }
        #[cfg(not(windows))]
        let _ = (path, checked);
    }

    /// Once per PadRelay profile folder: offer to remove a PadRelay Legacy
    /// copy that is still installed. Never while playing or mid-edit, and
    /// only once the editor has been on screen for a moment.
    fn legacy_question(&mut self, w: &App) {
        if self.repair.asked || !cfg!(windows) || self.shell.offline {
            return;
        }
        let window = w.window();
        if !window.is_visible() || window.is_minimized() {
            return;
        }
        let shown = *self.repair.shown.get_or_insert_with(Instant::now);
        if shown.elapsed() < Duration::from_millis(1500)
            || w.get_welcome()
            || self.book.recovery
            || self.repair.task.is_some()
            || self.can_fix(w).is_err()
        {
            return;
        }
        self.repair.asked = true;
        let seen = self.book.store.directory().join(LEGACY_ASKED);
        if seen.symlink_metadata().is_ok() || !padrelay::health::legacy_installed() {
            return;
        }
        let remove = super::confirm(
            "PadRelay Legacy is still installed",
            "PadRelay Legacy can start at sign-in and compete with PadRelay for your controller.\n\nRemove PadRelay Legacy now? PadRelay downloads its Setup from GitHub and checks it. Setup removes Legacy, keeps your Legacy profiles and the usbip-win2 driver, and reopens PadRelay.\n\nChoose No to keep both. PadRelay will not ask again. You can remove Legacy later in Tools → Check setup.",
        );
        // Failing to save this optional marker must never block editing.
        let _ = std::fs::File::create_new(&seen);
        if remove {
            let started = self
                .setup(w)
                .and_then(|()| self.can_fix(w))
                .and_then(|()| self.start_fix(w, Fix::Legacy));
            if let Err(e) = started {
                w.set_hint(e.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_changes_name_only_what_setup_understands() {
        assert_eq!(key(Fix::Driver), "driver");
        assert_eq!(key(Fix::Legacy), "legacy");
        let setup = include_str!("../../packaging/windows/PadRelay-Next.iss");
        assert!(setup.contains("ChangeMode := Lowercase(ExpandConstant('{param:CHANGE|}'));"));
        for change in ["driver", "legacy"] {
            assert!(
                setup.contains(&format!("ChangeMode = '{change}'")),
                "{change}"
            );
        }
        // Setup writes the marker when the player keeps Legacy on its page.
        assert!(setup.contains(&format!("PadRelay-Next\\{LEGACY_ASKED}")));
    }
}

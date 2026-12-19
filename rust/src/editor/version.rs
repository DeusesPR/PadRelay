//! A check, a package download, and opening setup are separate decisions.
use super::{App, Editor, strings};
use crate::ui::ReleaseInfo;
use padrelay::signin;
use padrelay::updates::{Downloaded, Package, Transfer, Updates};
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

const STEAM_SETTINGS: &str = "steam://open/settings";
const UNAVAILABLE: &str = "Update checks are unavailable in this session.";
const REVIEW: &str = "Review the new version before downloading it.";

pub(super) struct TickResult {
    pub update: Option<Downloaded>,
    pub recheck_setup: bool,
}

pub(super) struct Version {
    checker: Option<Updates>,
    data_dir: PathBuf,
    preferred: Option<String>,
    saved: Option<Downloaded>,
    saved_note: Option<String>,
    transfer: Option<Transfer>,
    reviewing: bool,
    auto_open: bool,
    download_seq: u64,
    problem: String,
    offline: bool,
    signin: signin::Status,
    signin_error: String,
    signin_recheck_setup: bool,
    signin_task: Option<Receiver<Result<signin::Status, String>>>,
    /// What happened to the last in-app update, read once at startup.
    outcome: Option<Outcome>,
}

impl Version {
    pub fn new(w: &App, directory: &Path, offline: bool, after_update: bool) -> Self {
        let supported = cfg!(any(windows, target_os = "linux"));
        w.set_version(padrelay::build_label().into());
        w.set_can_check(!offline && supported);
        let initial_signin = if offline || !cfg!(windows) {
            signin::Status::Unsupported
        } else {
            signin::status()
        };
        let state = Self {
            checker: (!offline && supported).then(|| Updates::new(directory)),
            data_dir: directory.to_path_buf(),
            preferred: None,
            transfer: None,
            saved: None,
            saved_note: None,
            reviewing: false,
            auto_open: false,
            download_seq: 0,
            problem: String::new(),
            offline,
            signin: initial_signin,
            signin_error: String::new(),
            signin_recheck_setup: false,
            signin_task: None,
            // Setup reopens PadRelay with --after-update once it is done or
            // canceled. Any other start leaves the note while Setup still
            // runs (waiting on a dialog), so the result is never guessed.
            outcome: (cfg!(windows) && !offline && (after_update || !setup_running()))
                .then(|| take_attempt(&attempt_file(directory)))
                .flatten(),
        };
        state.refresh(w);
        state
    }

    /// The result of the last in-app update, for the startup hint.
    pub fn outcome_note(&self) -> Option<&str> {
        self.outcome.as_ref().map(|o| o.note.as_str())
    }

    /// Setup just added the driver or removed Legacy: show the new state.
    pub fn outcome_check(&self) -> bool {
        self.outcome.as_ref().is_some_and(|o| o.check)
    }

    /// A fresh folder for a verified download, keeping a saved update.
    pub(super) fn new_folder(&mut self, sha256: &str) -> Result<PathBuf, String> {
        self.download_seq = self.download_seq.wrapping_add(1);
        let preserve = self.saved.as_ref().and_then(|s| s.path().parent());
        prepare_update_folder_in(
            &updates_root(&self.data_dir),
            sha256,
            self.download_seq,
            preserve,
        )
    }

    /// Where the next start finds what the Setup about to open was for.
    #[cfg(windows)]
    pub(super) fn attempt(&self) -> PathBuf {
        attempt_file(&self.data_dir)
    }

    fn apply_signin(&self, w: &App) {
        w.set_show_signin(cfg!(windows));
        w.set_signin_busy(self.signin_task.is_some());
        w.set_signin_enabled(self.signin.is_enabled());
        w.set_signin_removable(!self.offline && self.signin.needs_repair());
        w.set_signin_can_change(
            !self.offline
                && self.signin.is_supported()
                && (self.signin.is_installed() || self.signin != signin::Status::DriverMissing),
        );
        w.set_signin_action(self.signin.primary_action_label().into());
        w.set_signin_status(
            if self.offline {
                "Sign-in controller settings are unavailable in offline preview."
            } else {
                self.signin.summary()
            }
            .into(),
        );
        w.set_signin_error(self.signin_error.as_str().into());
    }

    pub(super) fn clear_signin_error(&mut self, w: &App) {
        if !self.signin_error.is_empty() {
            self.signin_error.clear();
            w.set_signin_error("".into());
        }
    }

    fn refresh_signin_status(&mut self, w: &App) {
        if !self.offline && cfg!(windows) {
            self.signin = signin::status();
        }
        self.apply_signin(w);
    }

    pub(super) fn start_signin_repair(&mut self, w: &App, from_health: bool) -> Result<(), String> {
        if self.offline || !cfg!(windows) {
            return Err("Windows sign-in configuration is unavailable in this session.".into());
        }
        if self.signin_task.is_some() {
            return Ok(());
        }
        self.signin_error.clear();
        self.signin_recheck_setup = from_health;
        let owner = super::dialog::owner_hwnd();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("padrelay-signin".into())
            .spawn(move || {
                let _ = tx.send(signin::repair_from_ui(owner));
            })
            .map_err(|e| format!("Could not start sign-in setup task: {e}"))?;
        self.signin_task = Some(rx);
        self.apply_signin(w);
        w.set_hint("Confirm the Windows prompt to update sign-in controller support.".into());
        Ok(())
    }

    fn start_signin_change(&mut self, w: &App, force_disable: bool) -> Result<(), String> {
        if self.offline || !cfg!(windows) {
            return Err("Windows sign-in configuration is unavailable in this session.".into());
        }
        if self.signin_task.is_some() {
            return Ok(());
        }
        self.signin_error.clear();
        self.signin_recheck_setup = false;
        let current = self.signin;
        let owner = super::dialog::owner_hwnd();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("padrelay-signin".into())
            .spawn(move || {
                let _ = tx.send(signin::toggle_or_repair_from_ui_with_owner(
                    current,
                    force_disable,
                    owner,
                ));
            })
            .map_err(|e| format!("Could not start sign-in setup task: {e}"))?;
        self.signin_task = Some(rx);
        self.apply_signin(w);
        w.set_hint("Confirm the Windows prompt to update sign-in controller support.".into());
        Ok(())
    }

    fn refresh(&self, w: &App) {
        self.apply_signin(w);
        let outcome = self.outcome.as_ref().filter(|o| !o.check);
        w.set_update_note(outcome.map_or("", |o| o.note.as_str()).into());
        w.set_update_note_failed(outcome.is_some_and(|o| o.failed));
        w.set_update_log_ready(
            outcome.is_some_and(|o| o.log.as_ref().is_some_and(|l| l.is_file())),
        );
        if let Some(updates) = &self.checker {
            w.set_update_ready(updates.available().is_some());
            w.set_checking_version(updates.busy());
            w.set_auto_check(updates.enabled());
            w.set_update_status(updates.summary().into());
            w.set_schedule(updates.schedule().into());
            if w.get_page() == "release" {
                self.render_release(w, updates);
            }
        } else {
            w.set_update_status(UNAVAILABLE.into());
            w.set_schedule("Last automatic check   —\nNext automatic check   Disabled".into());
        }
    }

    fn selected(&self, packages: &[Package]) -> usize {
        self.preferred
            .as_ref()
            .and_then(|name| packages.iter().position(|p| p.name() == name))
            .unwrap_or(0)
    }

    fn current<'a>(&self, updates: &'a Updates) -> Option<&'a Package> {
        let packages = updates.packages();
        packages.get(self.selected(packages))
    }

    fn render_release(&self, w: &App, updates: &Updates) {
        let packages = updates.packages();
        let mut info = ReleaseInfo {
            available: updates.available().unwrap_or_default().into(),
            formats: strings(packages.iter().map(Package::label)),
            selected: self.selected(packages) as i32,
            progress: self.transfer.as_ref().map_or(-1, |t| t.percent() as i32),
            reviewing: self.reviewing,
            problem: self.problem.as_str().into(),
            notes: updates.notes().into(),
            playing: w.get_playing(),
            ..Default::default()
        };
        if let Some(p) = self.current(updates) {
            info.name = p.name().into();
            info.digest = p.sha256().into();
            info.size = format!("{:.1} MiB", p.size_bytes() as f64 / 1_048_576.0).into();
            info.auto_quit = cfg!(windows);
            if self.saved.as_ref().is_some_and(|f| f.package() == p) {
                info.saved = true;
                info.saved_note = self
                    .saved_note
                    .as_deref()
                    .unwrap_or("Saved and verified.")
                    .into();
            }
        }
        w.set_release_info(info);
    }

    fn cancel(&mut self) {
        self.transfer = None;
        self.reviewing = false;
        self.auto_open = false;
        self.problem.clear();
    }

    pub fn choose(&mut self, w: &App, n: usize) {
        if w.get_page() == "release"
            && self.transfer.is_none()
            && let Some(package) = self.checker.as_ref().and_then(|u| u.packages().get(n))
        {
            self.preferred = Some(package.name().to_owned());
            self.saved_note = None;
            self.problem.clear();
            self.refresh(w);
        }
    }

    fn begin(&mut self, w: &App, open: bool) -> Result<(), String> {
        if w.get_page() != "release" || self.transfer.is_some() {
            return Ok(());
        }
        let updates = self.checker.as_ref().ok_or(UNAVAILABLE)?;
        let package = self
            .current(updates)
            .ok_or("Check again for a verified package.")?;
        self.problem.clear();
        if open {
            let saved = self
                .saved
                .as_ref()
                .filter(|f| f.package() == package)
                .ok_or("Download and verify the package first.")?;
            self.transfer = Some(saved.recheck()?);
            self.reviewing = true;
            self.auto_open = false;
        } else {
            let sha256 = package.sha256().to_owned();
            let folder = self.new_folder(&sha256)?;
            let package = self
                .current(self.checker.as_ref().ok_or(UNAVAILABLE)?)
                .ok_or("Check again for a verified package.")?;
            self.transfer = Some(package.download(&folder)?);
            self.reviewing = false;
            self.saved_note = None;
            // Install as soon as it is verified, unless the player is busy
            // by then (playing, editing, minimized): then they choose.
            self.auto_open = true;
        }
        self.refresh(w);
        Ok(())
    }

    fn fail(&mut self, w: &App, message: impl Into<String>) {
        self.problem = message.into();
        self.refresh(w);
    }

    fn keep_saved(&mut self, w: &App, saved: Downloaded, note: String) {
        self.saved = Some(saved);
        self.saved_note = Some(note);
        self.refresh(w);
    }

    // Consume the request exactly once. A user leaving Review while a check
    // is pending cannot be surprised by a delayed installer or app exit.
    pub(super) fn tick(&mut self, w: &App, can_open: bool) -> TickResult {
        let mut refresh = false;
        let mut ready = None;
        let mut recheck_setup = false;
        if let Some(rx) = &self.signin_task {
            match rx.try_recv() {
                Ok(Ok(next)) => {
                    self.signin = next;
                    self.signin_error.clear();
                    self.signin_task = None;
                    let from_health = std::mem::take(&mut self.signin_recheck_setup);
                    self.apply_signin(w);
                    w.set_hint(next.summary().into());
                    if from_health && w.get_page() == "health" {
                        recheck_setup = true;
                    }
                }
                Ok(Err(error)) => {
                    self.signin_task = None;
                    self.signin_recheck_setup = false;
                    self.signin_error = error.clone();
                    self.refresh_signin_status(w);
                    w.set_hint(error.into());
                }
                Err(TryRecvError::Disconnected) => {
                    self.signin_task = None;
                    self.signin_recheck_setup = false;
                    self.signin_error = "Sign-in service task stopped unexpectedly.".into();
                    self.refresh_signin_status(w);
                    w.set_hint(self.signin_error.as_str().into());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.transfer.is_some() && w.get_page() != "release" {
            self.cancel();
        }
        if let Some(transfer) = &self.transfer {
            let Some(result) = transfer.poll() else {
                let percent = transfer.percent() as i32;
                if percent != w.get_release_info().progress {
                    self.refresh(w);
                }
                return TickResult {
                    update: None,
                    recheck_setup,
                };
            };
            refresh = true;
            self.transfer = None;
            let opening = std::mem::take(&mut self.reviewing);
            match result {
                Ok(saved) if !opening => {
                    self.saved_note = Some(if cfg!(windows) {
                        "Saved and verified. Ready to open setup.".to_owned()
                    } else {
                        format!("Saved and verified: {}", saved.path().display())
                    });
                    self.saved = Some(saved);
                    if std::mem::take(&mut self.auto_open) {
                        if can_open && w.window().is_visible() && !w.window().is_minimized() {
                            if let Some(saved) = self.saved.as_ref() {
                                match saved.recheck() {
                                    Ok(transfer) => {
                                        self.transfer = Some(transfer);
                                        self.reviewing = true;
                                    }
                                    Err(e) => self.problem = e,
                                }
                            }
                        } else {
                            self.problem = if cfg!(windows) && w.get_playing() {
                                "Download verified. Stop playing, then choose Install & restart."
                            } else if cfg!(windows) {
                                "Download verified. Choose Install & restart when you are ready."
                            } else {
                                "Download verified. Choose Open package when you are ready."
                            }
                            .into();
                        }
                    }
                }
                Ok(saved) => {
                    if can_open && w.window().is_visible() && !w.window().is_minimized() {
                        ready = Some(saved);
                    } else {
                        self.saved = Some(saved);
                        self.problem = if cfg!(windows) && w.get_playing() {
                            "Download verified. Stop playing, then choose Install & restart."
                        } else {
                            "Setup was paused. Reopen it when you are ready."
                        }
                        .into();
                    }
                }
                Err(e) => {
                    if opening {
                        self.saved = None;
                        self.saved_note = None;
                    }
                    self.problem = e;
                    // Revalidate the badge after a failed download, including
                    // the case where the publisher withdrew this release.
                    if let Some(check) = &mut self.checker {
                        check.manual();
                    }
                }
            }
        }
        if self.checker.as_mut().is_some_and(Updates::tick) || refresh {
            #[cfg(target_os = "linux")]
            if self.preferred.is_none()
                && let Some(check) = &self.checker
                && check.packages().len() > 1
            {
                let suffix = if Path::new("/etc/debian_version").exists() {
                    ".deb"
                } else if Path::new("/usr/bin/rpm").exists() {
                    ".rpm"
                } else {
                    ".tar.gz"
                };
                self.preferred = check
                    .packages()
                    .iter()
                    .find(|p| p.name().ends_with(suffix))
                    .map(|p| p.name().to_owned());
            }
            self.refresh(w);
        }
        TickResult {
            update: ready,
            recheck_setup,
        }
    }
}

impl Editor {
    pub(super) fn updates_from_tray(&mut self, w: &App, firmware: bool) -> Result<(), String> {
        if firmware
            && !self.shell.offline
            && !super::confirm(
                "Controller and puck firmware",
                "Open Steam Settings to check for firmware updates?\n\nChoose Controller in Steam to see what’s available.",
            )
        {
            return Ok(());
        }
        // Changing pages cancels an active transfer. A second tray click
        // should simply bring that existing download or review forward.
        if w.get_page() == "release" {
            return if firmware {
                self.update_command(w, "update-steam")
            } else {
                Ok(())
            };
        }
        self.update_command(w, "updates")?;
        let action = if firmware {
            "update-steam"
        } else if w.get_update_ready() {
            "update-review"
        } else {
            "update-check"
        };
        self.update_command(w, action)
    }

    pub(super) fn update_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if cmd == "updates" {
            self.version.cancel();
            self.version.clear_signin_error(w);
            w.set_capturing(false);
            w.set_listening(false);
            w.set_page("updates".into());
            self.version.refresh_signin_status(w);
            self.version.refresh(w);
            w.set_hint(
                "Checks exclude PadRelay Legacy. You choose when to install updates.".into(),
            );
            return Ok(());
        }
        if matches!(cmd, "update-signin" | "update-signin-disable") {
            return self
                .version
                .start_signin_change(w, cmd == "update-signin-disable");
        }
        if cmd == "update-log" {
            let log = self
                .version
                .outcome
                .as_ref()
                .and_then(|o| o.log.clone())
                .ok_or("No setup log was saved.")?;
            if !open_with_system(log.as_os_str()) {
                return Err(format!("Open the setup log at {}", log.display()));
            }
            return Ok(());
        }
        if cmd == "update-steam" {
            if self.shell.offline {
                return Err(
                    "Open Steam Settings and choose Controller to check for firmware.".into(),
                );
            }
            open_link(STEAM_SETTINGS)?;
            w.set_hint("In Steam Settings, choose Controller to check firmware.".into());
            return Ok(());
        }
        let can_open = self.can_open_update(w);
        let updates = self.version.checker.as_mut().ok_or(UNAVAILABLE)?;
        match cmd {
            "update-auto" => updates.set_enabled(!updates.enabled())?,
            "update-check" if !updates.busy() && self.version.transfer.is_none() => {
                self.version.problem.clear();
                updates.manual();
            }
            "update-review" if !updates.busy() && updates.available().is_some() => {
                w.set_page("release".into());
                w.set_hint(REVIEW.into());
                // On restart only the version is cached. Never enable the
                // download button until a live metadata check succeeds.
                if updates.packages().is_empty() {
                    updates.manual();
                }
            }
            "update-view" if !updates.busy() => {
                let page = updates.url().ok_or("Check for updates first.")?;
                open_link(page)?;
            }
            "update-download" => {
                // Downloading while playing is fine; installing waits.
                if !can_open && !self.can_download_update(w) {
                    return Err("Save or undo your edits before downloading an update.".into());
                }
                return self.version.begin(w, false);
            }
            "update-open" if can_open => return self.version.begin(w, true),
            "update-cancel" => self.version.cancel(),
            _ => {}
        }
        let tick = self.version.tick(w, can_open);
        if let Some(ready) = tick.update {
            self.launch_update(w, ready);
        }
        if tick.recheck_setup {
            let _ = self.setup(w);
        }
        self.version.refresh(w);
        Ok(())
    }

    pub(super) fn launch_update(&mut self, w: &App, ready: Downloaded) {
        let Some(path) = ready.checked_path().map(Path::to_path_buf) else {
            self.version.fail(w, "Verify the package again.");
            return;
        };
        #[cfg(windows)]
        {
            self.release_for_setup(w);
            let log = setup_log(&path);
            let attempt = attempt_file(&self.version.data_dir);
            let target = self.version.checker.as_ref().and_then(Updates::available);
            if let Some(to) = target {
                record_attempt(&attempt, to, log.as_deref(), None);
            }
            match open_windows_setup(&path, &setup_update_args(log.as_deref())) {
                Ok(()) => {
                    let _ = slint::quit_event_loop();
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&attempt);
                    self.reconnect_input(w);
                    let note = format!("Saved and verified: {}", path.display());
                    self.version.keep_saved(w, ready, note);
                    self.version.fail(w, e);
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            let portable = path.to_string_lossy().ends_with(".tar.gz");
            let target = if portable {
                path.parent().unwrap_or(&path)
            } else {
                &path
            };
            match open_linux_checked(target) {
                Ok(()) => {
                    let note = if portable {
                        format!(
                            "Saved and verified: {}. Extract it to update.",
                            path.display()
                        )
                    } else {
                        format!(
                            "Opened verified package: {}. Restart PadRelay after installing.",
                            path.display()
                        )
                    };
                    self.version.keep_saved(w, ready, note);
                }
                Err(_) => {
                    let note = format!("Saved and verified: {}", path.display());
                    let msg = if portable {
                        format!(
                            "Could not open folder automatically. Extract it from: {}",
                            path.display()
                        )
                    } else {
                        format!(
                            "Could not open package automatically. Install it from: {}",
                            path.display()
                        )
                    };
                    self.version.keep_saved(w, ready, note);
                    self.version.fail(w, msg);
                }
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let note = format!("Saved and verified: {}", path.display());
            self.version.keep_saved(w, ready, note);
        }
    }

    /// Stop the relay child completely before launching Setup so
    /// PadRelay-Next.exe, SDL3.dll, and virtual Xbox endpoints are free.
    #[cfg(windows)]
    pub(super) fn release_for_setup(&mut self, w: &App) {
        self.route.cancel_launch();
        self.route.drain_change();
        self.client = None;
        w.set_playing(false);
        self.opening = false;
        self.players.matcher = None;
        self.snapshot = super::Snapshot::default();
        self.status(w);
    }

    /// Installing on Windows closes PadRelay and its virtual controller, so it
    /// also waits until the player stops playing. Downloading does not.
    pub(super) fn can_open_update(&self, w: &App) -> bool {
        self.can_download_update(w) && !(cfg!(windows) && w.get_playing())
    }

    fn can_download_update(&self, w: &App) -> bool {
        !self.shell.offline
            && !self.opening
            && !self.book.dirty()
            && !w.get_creating()
            && !w.get_ask_resume()
            && w.get_page() == "release"
    }
}

/// The result of the last in-app update, shown once on the next start.
struct Outcome {
    note: String,
    failed: bool,
    log: Option<PathBuf>,
    /// Setup ran to add the driver or remove Legacy, not to update: the
    /// next start opens Check setup, which shows what changed.
    check: bool,
}

/// Written just before Setup starts; read and removed on the next start.
#[derive(serde::Serialize, serde::Deserialize)]
struct Attempt {
    from: String,
    to: String,
    #[serde(default)]
    log: Option<PathBuf>,
    /// `driver` or `legacy`: Setup's `/CHANGE=` for this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    change: Option<String>,
}

fn attempt_file(data_dir: &Path) -> PathBuf {
    updates_root(data_dir).join("last-update.json")
}

#[cfg(windows)]
pub(super) fn record_attempt(file: &Path, to: &str, log: Option<&Path>, change: Option<&str>) {
    let attempt = Attempt {
        from: env!("CARGO_PKG_VERSION").to_owned(),
        to: to.to_owned(),
        log: log.map(Path::to_path_buf),
        change: change.map(str::to_owned),
    };
    if let Ok(json) = serde_json::to_vec(&attempt) {
        let _ = std::fs::write(file, json);
    }
}

/// PadRelay's Setup holds this mutex (`SetupMutex`) while it runs.
fn setup_running() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> isize;
            fn CloseHandle(handle: isize) -> i32;
        }
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let name: Vec<u16> = SETUP_MUTEX.encode_utf16().chain([0]).collect();
        // SAFETY: the name is terminated; a returned handle is closed at once.
        let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) };
        if h != 0 {
            unsafe { CloseHandle(h) };
            return true;
        }
    }
    false
}

#[cfg(any(windows, test))]
const SETUP_MUTEX: &str = "PadRelayNextSetup";

fn take_attempt(file: &Path) -> Option<Outcome> {
    let bytes = std::fs::read(file).ok()?;
    let _ = std::fs::remove_file(file);
    if bytes.len() > 8192 {
        return None;
    }
    let attempt: Attempt = serde_json::from_slice(&bytes).ok()?;
    Some(outcome(&attempt, env!("CARGO_PKG_VERSION")))
}

fn outcome(attempt: &Attempt, running: &str) -> Outcome {
    if attempt.change.is_some() {
        return Outcome {
            note: "Setup is done. Check setup shows the result.".into(),
            failed: false,
            log: None,
            check: true,
        };
    }
    let done = match (
        semver::Version::parse(running),
        semver::Version::parse(&attempt.to),
    ) {
        (Ok(now), Ok(to)) => now >= to,
        _ => running == attempt.to,
    };
    let to = &attempt.to;
    if done {
        Outcome {
            note: format!("PadRelay was updated to {to}."),
            failed: false,
            log: None,
            check: false,
        }
    } else {
        Outcome {
            note: format!(
                "The update to {to} was canceled or did not finish. PadRelay {} was not changed.",
                attempt.from
            ),
            failed: true,
            log: attempt.log.clone(),
            check: false,
        }
    }
}

fn updates_root(fallback_dir: &Path) -> PathBuf {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(local).join("PadRelay-Next").join("updates");
    }
    #[cfg(not(windows))]
    {
        if let Some(cache) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(cache).join("PadRelay-Next").join("updates");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".cache")
                .join("PadRelay-Next")
                .join("updates");
        }
    }
    let temp = std::env::temp_dir();
    if !temp.as_os_str().is_empty() {
        temp.join("PadRelay-Next-updates")
    } else {
        fallback_dir.join("updates")
    }
}

fn prepare_update_folder_in(
    root: &Path,
    sha256: &str,
    seq: u64,
    preserve: Option<&Path>,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root)
        .map_err(|_| "Could not prepare a local folder for the update.".to_owned())?;
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if preserve.is_some_and(|keep| keep == path) {
                continue;
            }
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("v-"))
            {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
    let raw: String = sha256
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(12)
        .collect();
    let short = if raw.is_empty() { "pkg" } else { raw.as_str() };
    let pid = std::process::id();
    for attempt in 0..16u64 {
        let dir = root.join(format!("v-{short}-{pid}-{}", seq.wrapping_add(attempt)));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Could not prepare a local folder for the update.".to_owned()),
        }
    }
    Err("Could not prepare a local folder for the update.".to_owned())
}

fn valid_page(url: &str) -> bool {
    let Some(tag) =
        url.strip_prefix("https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-")
    else {
        return false;
    };
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    tag.split('.').count() == 3
        && tag
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

/// Only open built-in destinations. No profile information, attachments
/// or other player-supplied text becomes part of an outgoing URL.
#[derive(Clone, Copy)]
pub(super) enum Community {
    Layouts,
    Share,
    Help,
}

impl Community {
    fn url(self) -> &'static str {
        match self {
            Self::Layouts => {
                "https://github.com/DeusesPR/PadRelay/issues?q=is%3Aissue%20label%3Alayout"
            }
            Self::Share => "https://github.com/DeusesPR/PadRelay/issues/new?template=layout.md",
            Self::Help => "https://github.com/DeusesPR/PadRelay/issues/new?template=controls.md",
        }
    }

    pub fn open(self, offline: bool) {
        if !offline && !open_with_system(std::ffi::OsStr::new(self.url())) {
            super::dialog::notice(
                "Open GitHub",
                &format!("Open this address in a browser.\n\n{}", self.url()),
            );
        }
    }
}

pub(super) fn steam_library() -> Result<(), String> {
    open_with_system(std::ffi::OsStr::new("steam://open/games"))
        .then_some(())
        .ok_or_else(|| "Open Steam and choose Games → Add a Non-Steam Game.".into())
}

fn open_link(url: &str) -> Result<(), String> {
    if url != STEAM_SETTINGS && !valid_page(url) {
        return Err("This release link could not be verified.".into());
    }
    if open_with_system(std::ffi::OsStr::new(url)) {
        return Ok(());
    }
    if url == STEAM_SETTINGS {
        return Err("Open Steam Settings and choose Controller to check for firmware.".into());
    }
    Err(format!("Open this release in your browser. {url}"))
}

/// Arguments for PadRelay's own Setup when the in-app updater starts it:
/// a progress window only (no wizard pages), no restart, PadRelay reopened
/// when done. Setup still asks if a game or terminal session keeps PadRelay
/// open. The log goes beside the verified download when PadRelay could
/// create that file; otherwise Setup picks its own file in TEMP, because a
/// named log Setup cannot create aborts it after PadRelay has already quit.
#[cfg(any(windows, test))]
fn setup_update_args(log: Option<&Path>) -> String {
    let log = log.map_or_else(
        || "/LOG".to_owned(),
        |l| format!("/LOG=\"{}\"", l.display()),
    );
    format!("/SP- /SILENT /NORESTART /UPDATE=1 {log}")
}

/// Arguments for PadRelay's own Setup when Check setup starts it to add the
/// USB/IP driver (`driver`) or remove PadRelay Legacy (`legacy`): the wizard
/// shows only that question, already answered Install or Remove. Windows
/// asks for permission before the driver installs, and Setup offers a
/// restart if the driver needs one. PadRelay reopens when Setup closes.
#[cfg(any(windows, test))]
pub(super) fn setup_change_args(change: &str, log: Option<&Path>) -> String {
    let log = log.map_or_else(
        || "/LOG".to_owned(),
        |l| format!("/LOG=\"{}\"", l.display()),
    );
    format!("/SP- /CHANGE={change} {log}")
}

/// `setup.log` beside the verified download, if PadRelay can create it.
#[cfg(windows)]
pub(super) fn setup_log(setup: &Path) -> Option<PathBuf> {
    let log = setup.with_file_name("setup.log");
    std::fs::File::create(&log).is_ok().then_some(log)
}

#[cfg(windows)]
pub(super) fn open_windows_setup(path: &Path, args: &str) -> Result<(), String> {
    if path.is_absolute() {
        let args = std::ffi::OsString::from(args);
        if shell_open(path.as_os_str(), Some(&args)) {
            return Ok(());
        }
    }
    Err(format!(
        "Could not open the installer automatically. Run it from: {}",
        path.display()
    ))
}

#[cfg(target_os = "linux")]
fn open_linux_checked(item: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    if !item.is_absolute() {
        return Err("Invalid update path.".into());
    }
    let mut child = Command::new("/usr/bin/xdg-open")
        .arg(item)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not start xdg-open.".to_owned())?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err("xdg-open could not open the update.".into()),
            Ok(None) if Instant::now() >= deadline => {
                let _ = std::thread::Builder::new()
                    .name("padrelay-update-open".into())
                    .spawn(move || {
                        let _ = child.wait();
                    });
                return Ok(());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => return Err("Could not check xdg-open status.".into()),
        }
    }
}

/// Opens a file or page through the Windows shell, with optional arguments.
#[cfg(windows)]
fn shell_open(item: &std::ffi::OsStr, args: Option<&std::ffi::OsStr>) -> bool {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            action: *const u16,
            path: *const u16,
            args: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }
    use std::os::windows::ffi::OsStrExt;
    let page: Vec<u16> = item.encode_wide().chain([0]).collect();
    let args: Option<Vec<u16>> = args.map(|a| a.encode_wide().chain([0]).collect());
    let open = [111u16, 112, 101, 110, 0];
    let status = unsafe {
        ShellExecuteW(
            0,
            open.as_ptr(),
            page.as_ptr(),
            args.as_ref().map_or(std::ptr::null(), |a| a.as_ptr()),
            std::ptr::null(),
            1,
        )
    };
    status > 32
}

fn open_with_system(item: &std::ffi::OsStr) -> bool {
    #[cfg(windows)]
    {
        shell_open(item, None)
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "linux")]
        {
            use std::process::{Command, Stdio};
            if let Ok(mut child) = Command::new("/usr/bin/xdg-open")
                .arg(item)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                let _ = std::thread::Builder::new()
                    .name("padrelay-browser".into())
                    .spawn(move || {
                        let _ = child.wait();
                    });
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Attempt, Community, outcome, prepare_update_folder_in, setup_change_args,
        setup_update_args, take_attempt, valid_page,
    };
    use std::path::Path;

    #[test]
    fn update_staging_creates_unique_dirs_prunes_stale_and_keeps_unrelated_entries() {
        let root = tempfile::tempdir().unwrap();
        let unrelated_dir = root.path().join("keep-me");
        let unrelated_file = root.path().join("notes.txt");
        let stale = root.path().join("v-old123456789-1-1");
        std::fs::create_dir(&unrelated_dir).unwrap();
        std::fs::write(&unrelated_file, b"keep").unwrap();
        std::fs::create_dir(&stale).unwrap();
        std::fs::write(stale.join("old.exe"), b"old").unwrap();

        let first = prepare_update_folder_in(root.path(), "fd585e62a091f0f8", 1, None).unwrap();
        assert!(first.starts_with(root.path()));
        assert!(
            first
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("v-fd585e62a091-")
        );
        assert!(!stale.exists());
        assert!(unrelated_dir.exists());
        assert!(unrelated_file.exists());

        let preserved =
            prepare_update_folder_in(root.path(), "fd585e62a091f0f8", 2, Some(&first)).unwrap();
        assert!(first.exists());
        assert!(preserved.exists());

        let second = prepare_update_folder_in(root.path(), "fd585e62a091f0f8", 3, None).unwrap();
        assert_ne!(first, second);
        assert!(!first.exists());
        assert!(!preserved.exists());
        assert!(second.exists());
        assert!(unrelated_dir.exists());
        assert!(unrelated_file.exists());
    }
    #[test]
    fn community_links_only_browse_layouts_or_open_blank_forms() {
        let issues = "https://github.com/DeusesPR/PadRelay/issues";
        for (link, path) in [
            (Community::Layouts, "?q=is%3Aissue%20label%3Alayout"),
            (Community::Share, "/new?template=layout.md"),
            (Community::Help, "/new?template=controls.md"),
        ] {
            assert_eq!(link.url().strip_prefix(issues), Some(path));
            assert!(!valid_page(link.url()));
            link.open(true);
        }
        assert!(
            include_str!("../../../.github/ISSUE_TEMPLATE/layout.md").contains("labels: layout")
        );
        assert!(include_str!("../../../.github/ISSUE_TEMPLATE/controls.md").contains("control"));
    }

    #[test]
    fn only_canonical_next_tags_can_open_the_browser() {
        let repo = "https://github.com/DeusesPR/PadRelay/releases/tag/";
        for tag in ["padrelay-next-1.0.0", "padrelay-next-v2.13.9"] {
            assert!(valid_page(&format!("{repo}{tag}")));
        }
        for tag in [
            "v2.0.0",
            "padrelay-next-v2.0.0/..",
            "padrelay-next-0.1.",
            "padrelay-next-4.5.6?path=test",
            "padrelay-next-4.5.6#install",
            "padrelay-next-4.5.6\n",
        ] {
            assert!(!valid_page(&format!("{repo}{tag}")));
        }
        assert!(!valid_page("file:///settings"));
    }

    #[test]
    fn in_app_updates_run_setup_quietly_and_reopen_padrelay() {
        let log = Path::new(r"C:\Users\Someone\AppData\Local\PadRelay-Next\updates\setup.log");
        let args = setup_update_args(Some(log));
        assert_eq!(
            args,
            r#"/SP- /SILENT /NORESTART /UPDATE=1 /LOG="C:\Users\Someone\AppData\Local\PadRelay-Next\updates\setup.log""#
        );
        assert!(!args.contains("/VERYSILENT") && !args.contains("/SUPPRESSMSGBOXES"));
        assert_eq!(
            setup_update_args(None),
            "/SP- /SILENT /NORESTART /UPDATE=1 /LOG"
        );
        let setup = include_str!("../../packaging/windows/PadRelay-Next.iss");
        assert!(setup.contains("UpdateMode := ExpandConstant('{param:UPDATE|0}') = '1';"));
        assert!(
            setup.contains(&format!("SetupMutex={}\n", super::SETUP_MUTEX))
                || setup.contains(&format!("SetupMutex={}\r\n", super::SETUP_MUTEX))
        );
    }

    #[test]
    fn the_next_start_reports_how_the_last_update_ended() {
        let attempt = |to: &str| Attempt {
            from: "2.0.5".into(),
            to: to.into(),
            log: Some("C:/updates/v-1/setup.log".into()),
            change: None,
        };
        let done = outcome(&attempt("2.0.6"), "2.0.6");
        assert!(!done.failed && done.log.is_none() && !done.check);
        assert_eq!(done.note, "PadRelay was updated to 2.0.6.");
        let failed = outcome(&attempt("2.0.6"), "2.0.5");
        assert!(failed.failed);
        assert_eq!(
            failed.note,
            "The update to 2.0.6 was canceled or did not finish. PadRelay 2.0.5 was not changed."
        );
        assert_eq!(
            failed.log.as_deref(),
            Some(Path::new("C:/updates/v-1/setup.log"))
        );

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("last-update.json");
        std::fs::write(&file, serde_json::to_vec(&attempt("99.0.0")).unwrap()).unwrap();
        assert!(take_attempt(&file).unwrap().failed);
        assert!(!file.exists(), "the note is shown once");
        assert!(take_attempt(&file).is_none());
        std::fs::write(&file, b"not json").unwrap();
        assert!(take_attempt(&file).is_none() && !file.exists());
    }

    #[test]
    fn check_setup_reruns_its_own_setup_for_one_question() {
        let log = Path::new(r"C:\Users\Someone\AppData\Local\PadRelay-Next\updates\setup.log");
        assert_eq!(
            setup_change_args("driver", Some(log)),
            r#"/SP- /CHANGE=driver /LOG="C:\Users\Someone\AppData\Local\PadRelay-Next\updates\setup.log""#
        );
        let legacy = setup_change_args("legacy", None);
        assert_eq!(legacy, "/SP- /CHANGE=legacy /LOG");
        // A visible wizard: Setup asks, and offers a restart the driver needs.
        assert!(
            !legacy.contains("SILENT")
                && !legacy.contains("NORESTART")
                && !legacy.contains("UPDATE")
        );

        // The next start opens Check setup instead of reporting an update.
        let change = Attempt {
            from: "2.0.6".into(),
            to: "2.0.6".into(),
            log: None,
            change: Some("driver".into()),
        };
        let shown = outcome(&change, "2.0.6");
        assert!(shown.check && !shown.failed && shown.log.is_none());
        assert!(!shown.note.contains("updated"));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("last-update.json");
        std::fs::write(&file, serde_json::to_vec(&change).unwrap()).unwrap();
        assert!(take_attempt(&file).unwrap().check);
        // A 2.0.5 marker has no change and still reads as an update.
        std::fs::write(&file, br#"{"from":"2.0.5","to":"2.0.6"}"#).unwrap();
        assert!(!take_attempt(&file).unwrap().check);
    }
}

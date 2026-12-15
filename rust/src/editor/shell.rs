//! Sign-in and tray actions share the same pause/save path as the editor.
use super::{App, Editor, Matching, Request, confirm};
use padrelay::tray::{self, Command, Tray};
use slint::ComponentHandle;

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub(super) struct Shell {
    pub offline: bool,
    pub tray: Option<Tray>,
    popup: Option<crate::popup::Popup>,
    initializing: Option<Receiver<(Option<Tray>, bool)>>,
    panel_deadline: Instant,
    deferred: Option<Command>,
    startup: bool,
    minimized: bool,
    restoring: bool,
    status: Option<(bool, bool, bool)>,
}

impl Shell {
    pub fn new(offline: bool) -> Self {
        // A desktop bus or shell can take time to respond at sign-in.
        let initializing = if offline {
            None
        } else {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("padrelay-shell".into())
                .spawn(move || {
                    let _ = tx.send((Tray::start().ok(), tray::startup_enabled()));
                })
                .ok()
                .map(|_| rx)
        };
        Self {
            offline,
            tray: None,
            popup: None,
            initializing,
            panel_deadline: Instant::now() + Duration::from_secs(4),
            deferred: None,
            startup: false,
            minimized: false,
            restoring: false,
            status: None,
        }
    }
    pub(super) fn restore_from_controller(&mut self, w: &App) {
        self.restoring = true;
        super::focus::show(w);
    }
    fn ready(&mut self, w: &App) {
        let Some(rx) = &self.initializing else { return };
        match rx.try_recv() {
            Ok((tray, startup)) => {
                self.tray = tray;
                self.startup = startup;
                w.set_startup(startup);
                w.set_can_startup(cfg!(any(windows, target_os = "linux")));
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {}
        }
        self.initializing = None;
        self.status = None;
    }
    fn attached(&self) -> bool {
        self.tray.as_ref().is_some_and(Tray::is_active)
    }
    fn sync(&mut self, w: &App) {
        #[cfg(target_os = "linux")]
        if let Some(high) = self.tray.as_ref().and_then(Tray::take_contrast) {
            crate::display::desktop_contrast(w, high);
        }
        #[cfg(target_os = "linux")]
        if let Some(reduced) = self.tray.as_ref().and_then(Tray::take_reduced_motion) {
            w.global::<crate::ui::Highlight>()
                .set_desktop_reduces_motion(reduced);
        }
        let attached = self.attached();
        if w.get_has_tray() != attached {
            w.set_has_tray(attached);
        }
        let state = (w.get_playing(), self.startup, w.get_update_ready());
        if self.status != Some(state) {
            if let Some(tray) = &mut self.tray {
                tray.status(state.0, state.1, state.2);
            }
            self.status = Some(state);
        }
    }
    pub fn toggle_startup(&mut self, w: &App) -> Result<(), String> {
        if self.offline || !w.get_can_startup() {
            return Err("Sign-in startup is unavailable in this session.".into());
        }
        tray::set_startup(!self.startup)?;
        self.startup = tray::startup_enabled();
        w.set_startup(self.startup);
        w.set_hint(
            if self.startup {
                "PadRelay Next will start in Play mode at sign-in."
            } else {
                "PadRelay Next will start only when you open it."
            }
            .into(),
        );
        Ok(())
    }
}

impl Editor {
    pub(super) fn notify(&mut self, title: &str, body: &str, corner: u8, ms: u32, battery: bool) {
        if self.shell.offline {
            return;
        }
        if !self
            .shell
            .popup
            .get_or_insert_with(crate::popup::Popup::new)
            .show(title, body, corner, ms, battery)
            && let Some(tray) = &mut self.shell.tray
        {
            tray.notify(title, body);
        }
    }
    pub(super) fn start_play(&mut self, w: &App) -> Result<(), String> {
        // Plain Play and sign-in never save a draft as a side effect.
        if w.get_creating() || self.book.dirty() {
            return Err("Finish your edits and choose Save & play first.".into());
        }
        self.play_saved_revision(w)
    }

    pub(super) fn play_saved_revision(&mut self, w: &App) -> Result<(), String> {
        // Keep the game's current profile until focus returns from the
        // editor. A transient switch to Default would reset held inputs.
        self.send(Request::Play(
            self.players.resolve(),
            self.book.store.revision(),
        ))?;
        self.players.matcher = Matching::start(&self.book.library, self.players.automatic);
        if !self.background.parked() {
            self.close_panel(w);
        }
        self.opening = true;
        self.after_pause = super::AfterPause::Edit;
        w.set_hint("Starting game input…".into());
        Ok(())
    }
    /// Only defer showing the window once a Play request is in flight.
    pub fn login(&mut self, w: &App) -> bool {
        match self.start_play(w) {
            Ok(()) => true,
            Err(message) => {
                w.set_hint(message.into());
                false
            }
        }
    }
    /// Used by the window manager and the controller return binding. An
    /// incomplete draft must not slip into a running game.
    pub(super) fn request_resume(&mut self, w: &App) -> Result<(), String> {
        if self.opening || w.get_playing() {
            return Ok(());
        }
        if w.get_creating() || w.get_cal_running() {
            super::focus::show(w);
            return Err("Finish or cancel the current step before returning to play.".into());
        }
        if !self.book.dirty() {
            return self.start_play(w);
        }
        super::focus::show(w);
        w.set_capturing(false);
        w.set_resume_allowed(!self.book.recovery);
        w.set_ask_resume(true);
        Ok(())
    }

    pub(super) fn resume_choice(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if !matches!(cmd, "resume-cancel" | "resume-save" | "resume-saved") {
            return Ok(());
        }
        w.set_ask_resume(false);
        match cmd {
            "resume-save" => {
                let warning = self.book.save()?;
                self.refresh(w);
                if let Some(e) = warning {
                    return Err(format!("Saved. Backup failed. {e}"));
                }
                self.start_play(w)
            }
            "resume-saved" if w.get_page().is_empty() && !w.get_testing() => {
                self.play_preserving_view(w, None)
            }
            "resume-saved" => {
                self.book.park(&mut self.players, self.layer)?;
                self.layer = 0;
                if let Err(err) = self.play_saved_revision(w) {
                    self.recover_draft(w);
                    return Err(err);
                }
                self.refresh(w);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn recover_draft(&mut self, w: &App) {
        if !self.restore_view(w, true)
            && let Some(layer) = self.book.unpark(&mut self.players, None)
        {
            self.layer = layer;
            self.restart(w);
        }
    }

    /// Never leave a hidden editor behind without a way to reach it.
    pub fn close_requested(&mut self, w: &App) -> bool {
        if w.get_ask_resume() {
            w.set_ask_resume(false);
            return false;
        }
        // Explorer or a Linux panel can disappear between two UI ticks.
        // Decide whether Close means Minimize using the live icon state.
        if self.shell.attached() && self.client.is_some() {
            if w.get_playing() {
                w.window().set_minimized(true);
            } else if let Err(e) = self.request_resume(w) {
                w.set_hint(e.into());
            }
            return false;
        }
        !(self.book.dirty() || w.get_creating())
            || confirm(
                "Quit PadRelay Next?",
                "Discard the unsaved changes and quit?",
            )
    }

    pub(super) fn quit(&mut self, w: &App) -> Result<(), String> {
        self.tray_command(w, Command::Quit)
    }

    fn tray_command(&mut self, w: &App, cmd: Command) -> Result<(), String> {
        if w.get_ask_resume() {
            if cmd != Command::Quit {
                super::focus::show(w);
                return Ok(());
            }
            w.set_ask_resume(false);
        }
        match cmd {
            Command::Input => {
                super::focus::show(w);
                self.command(w, "input")
            }
            Command::Play if self.client.is_none() => {
                super::focus::show(w);
                self.command(w, "input")
            }
            Command::Play if !w.get_playing() => self.request_resume(w),
            Command::Play | Command::Editor | Command::Test => {
                super::focus::show(w);
                if w.get_playing() || (cmd == Command::Test && !w.get_testing()) {
                    if cmd == Command::Test && w.get_creating() {
                        return Err("Finish the switch shortcut before testing.".into());
                    }
                    self.command(w, if cmd == Command::Test { "test" } else { "edit" })?;
                }
                Ok(())
            }
            Command::Players => {
                super::focus::show(w);
                self.command(w, "players")
            }
            Command::Updates | Command::Firmware => {
                super::focus::show(w);
                self.updates_from_tray(w, cmd == Command::Firmware)
            }
            Command::Startup => self.shell.toggle_startup(w),
            Command::Quit => {
                if self.book.dirty() || w.get_creating() {
                    super::focus::show(w);
                    if !confirm(
                        "Quit PadRelay Next?",
                        "Discard the unsaved changes and quit?",
                    ) {
                        return Ok(());
                    }
                }
                slint::quit_event_loop().map_err(|e| e.to_string())
            }
        }
    }
    /// Launching the desktop shortcut again follows the tray's Open editor path.
    /// Leave the request queued until any in-flight Play/Pause has settled.
    pub fn activate(&mut self, w: &App, instance: &crate::instance::Instance) {
        if !self.opening
            && instance.requested()
            && let Err(e) = self.tray_command(w, Command::Editor)
        {
            w.set_hint(e.into());
        }
    }

    pub(super) fn shell_tick(&mut self, w: &App) {
        self.shell.ready(w);
        let minimized = w.window().is_minimized();
        // A controller can reopen Edit before the window manager has
        // acknowledged the previous Play's minimize. Consume that late
        // transition until Edit gets focus, or a new Play takes over.
        if self.shell.restoring {
            self.shell.minimized = minimized;
            self.shell.restoring = !w.get_playing() && !super::focus::active(w);
        }
        // Keep a minimize or restore that happened while Pause was pending.
        if !self.opening && minimized != self.shell.minimized {
            self.shell.minimized = minimized;
            if self.client.is_some() {
                let result = if minimized
                    && !w.get_playing()
                    && !matches!(w.get_page().as_str(), "input-advanced" | "steam-tutorial")
                    && (w.get_can_play() || self.book.dirty() || w.get_creating())
                {
                    self.request_resume(w)
                } else if !minimized && w.get_playing() && self.background.resume_here(w) {
                    self.command(w, "edit")
                } else {
                    Ok(())
                };
                if let Err(e) = result {
                    super::focus::show(w);
                    w.set_hint(e.into());
                }
            }
        }
        if !self.opening
            && let Some(cmd) = self.shell.deferred.take()
            && let Err(e) = self.tray_command(w, cmd)
        {
            super::focus::show(w);
            w.set_hint(e.into());
        }
        while let Some(cmd) = self.shell.tray.as_mut().and_then(Tray::poll) {
            if self.opening && cmd != Command::Quit {
                // Opening the editor from the tray during sign-in is a real
                // request. Keep it until Play or Pause has replied.
                if cmd != Command::Play {
                    self.shell.deferred = Some(cmd);
                }
                continue;
            }
            if let Err(e) = self.tray_command(w, cmd) {
                super::focus::show(w);
                w.set_hint(e.into());
            }
        }
        self.shell.sync(w);
        // On desktops without a panel, or when the panel goes away, leave a
        // taskbar entry. A second shortcut launch can always reach the editor.
        if w.get_playing()
            && !w.window().is_visible()
            && (self.shell.initializing.is_none() || Instant::now() >= self.shell.panel_deadline)
            && !w.get_has_tray()
            && super::focus::ensure_visible(w)
        {
            w.window().set_minimized(true);
        }
    }
}

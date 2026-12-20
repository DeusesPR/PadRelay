//! Sign-in and tray actions share the same pause/save path as the editor.
use super::workspace::DraftChoice;
use super::{AfterPause, App, Editor, Matching, Request, confirm, focus};
use padrelay::relay::EditorShortcut;
use padrelay::tray::{self, Command, Tray};
use slint::ComponentHandle;

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

// Fullscreen games sometimes reclaim focus while their window manager
// is still restoring the editor. Wait for a short, continuous visit.
struct Activation {
    target: AfterPause,
    deadline: Instant,
    focused_since: Option<Instant>,
}

impl Activation {
    fn confirmed(&mut self, now: Instant, focused: bool) -> bool {
        if !focused {
            self.focused_since = None;
            return false;
        }
        now.saturating_duration_since(*self.focused_since.get_or_insert(now))
            >= Duration::from_millis(50)
    }
}

pub(super) struct Shell {
    pub offline: bool,
    pub tray: Option<Tray>,
    pub(super) popup: crate::popup::Popup,
    initializing: Option<Receiver<(Option<Tray>, bool)>>,
    panel_deadline: Instant,
    deferred: Option<Command>,
    startup: bool,
    minimized: bool,
    close_to_tray: bool,
    // Requesting activation and receiving focus are separate desktop events.
    // Until the latter arrives the relay must stay in Play, even at sign-in.
    activation: Option<Activation>,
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
            popup: crate::popup::Popup::new(),
            initializing,
            panel_deadline: Instant::now() + Duration::from_secs(4),
            deferred: None,
            startup: false,
            minimized: false,
            close_to_tray: false,
            activation: None,
            status: None,
        }
    }
    pub(super) fn activating(&self) -> bool {
        self.activation.is_some()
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
                "PadRelay will start in Play mode at sign-in."
            } else {
                "PadRelay will start only when you open it."
            }
            .into(),
        );
        Ok(())
    }
}

impl Editor {
    // Taskbar, tray, launcher and controller all go through the same
    // foreground check. A restore event by itself is never a pause.
    pub(super) fn request_editor(&mut self, target: AfterPause) {
        self.shell.activation = Some(Activation {
            target,
            deadline: Instant::now() + Duration::from_millis(1500),
            focused_since: None,
        });
    }

    pub(super) fn open_from_controller(&mut self, w: &App, shortcut: EditorShortcut) {
        if !w.get_playing() || self.opening || shortcut.player >= self.snapshot.ids.len() {
            return;
        }
        if let Some(activation) = &self.shell.activation {
            if let AfterPause::Controller(first) = activation.target
                && first.player == shortcut.player
                && first.id == shortcut.id
            {
                // A second tap cancels a slow switch without pausing the game.
                self.shell.activation = None;
                self.game_window = Default::default();
                w.window().set_minimized(true);
            }
            return;
        }
        self.game_window.remember();
        self.request_editor(AfterPause::Controller(shortcut));
        focus::show(w);
        w.window().request_redraw();
    }

    fn activation_tick(&mut self, w: &App, minimized: bool) {
        let Some(activation) = &mut self.shell.activation else {
            return;
        };
        self.shell.minimized = minimized;
        let now = Instant::now();
        let focused = focus::ready(w);
        if !w.get_playing() || self.opening {
            self.shell.activation = None;
            self.game_window = Default::default();
        } else if activation.confirmed(now, focused) {
            let target = activation.target;
            self.shell.activation = None;
            if let Err(error) = self.pause_for_editor(target) {
                self.game_window = Default::default();
                w.set_hint(error.into());
            }
        } else if !focused && now >= activation.deadline {
            // A game or compositor may refuse the request entirely. Do not
            // steal focus on a retry, flash a taskbar loop or send Pause.
            self.shell.activation = None;
            self.game_window = Default::default();
            w.window().set_minimized(true);
            self.notify(
                "PadRelay · Still playing",
                "Alt+Tab to PadRelay to edit",
                0,
                3000,
                false,
            );
        }
    }

    pub(super) fn notify(&mut self, title: &str, body: &str, corner: u8, ms: u32, battery: bool) {
        if self.shell.offline {
            return;
        }
        if !self.shell.popup.show(title, body, corner, ms, battery)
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
        self.send(Request::PlayWithEditor(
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
        if !matches!(
            cmd,
            "resume-cancel" | "resume-save" | "resume-saved" | "resume-discard"
        ) {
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
            "resume-saved" | "resume-discard" => {
                let choice = if cmd == "resume-discard" {
                    DraftChoice::Discard
                } else {
                    DraftChoice::Keep
                };
                self.book.park(&mut self.players, self.layer, choice)?;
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

    pub(super) fn leave_editor(&mut self, w: &App) {
        let closing = std::mem::take(&mut self.shell.close_to_tray);
        // An automatic switch must not minimize over a quick return to Edit.
        if !closing && self.background.auto_started() && focus::editor_focus(w) == Some(true) {
            return;
        }
        // Explorer can restart while a draft prompt or Play request is pending.
        if closing && self.shell.attached() {
            match w.hide() {
                Ok(()) => return,
                Err(e) => eprintln!("Could not hide the controller editor. {e}"),
            }
        }
        w.window().set_minimized(true);
    }

    /// Never leave a hidden editor behind without a way to reach it.
    pub fn close_requested(&mut self, w: &App) -> bool {
        if w.get_ask_resume() {
            self.shell.close_to_tray = false;
            w.set_ask_resume(false);
            return false;
        }
        if self.shell.attached() && self.client.is_some() {
            if let Err(e) = self.request_resume(w) {
                w.set_hint(e.into());
            } else {
                self.shell.close_to_tray = true;
                if w.get_playing() {
                    self.shell.activation = None;
                    self.game_window = Default::default();
                    self.leave_editor(w);
                }
            }
            return false;
        }
        !(self.book.dirty() || w.get_creating())
            || confirm("Quit PadRelay?", "Discard the unsaved changes and quit?")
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
                    if !confirm("Quit PadRelay?", "Discard the unsaved changes and quit?") {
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
        if instance.quit_requested() {
            // Setup is replacing PadRelay's files. Never discard edits for it:
            // show them instead and let the player choose Try again in Setup.
            if self.book.dirty() || w.get_creating() || w.get_cal_running() || w.get_listening() {
                super::focus::show(w);
                w.set_hint(
                    "Setup is waiting to update PadRelay. Finish or cancel what you are doing, save or undo your changes, then choose Try again in Setup."
                        .into(),
                );
            } else {
                // Returning from the event loop drops the relay child too.
                let _ = slint::quit_event_loop();
            }
            return;
        }
        if !self.opening
            && instance.requested()
            && let Err(e) = self.tray_command(w, Command::Editor)
        {
            w.set_hint(e.into());
        }
    }

    pub(super) fn shell_tick(&mut self, w: &App) {
        self.shell.ready(w);
        // Cancelled prompts and failed starts must not affect a later Play.
        if self.shell.close_to_tray && !self.opening && !w.get_ask_resume() {
            self.shell.close_to_tray = false;
        }
        let minimized = w.window().is_minimized();
        self.activation_tick(w, minimized);
        // A late restore can arrive even after an activation timed out.
        // Leave it pending until the player actually switches to the editor.
        // Players and Updates can still be opened during play without pausing.
        let restored =
            !minimized && self.shell.minimized && w.get_playing() && self.background.resume_here(w);
        if !self.opening && minimized != self.shell.minimized && (!restored || focus::ready(w)) {
            self.shell.minimized = minimized;
            if self.client.is_some() {
                let result = if minimized
                    && !w.get_playing()
                    && !matches!(w.get_page().as_str(), "input-advanced" | "steam-tutorial")
                    && (w.get_can_play() || self.book.dirty() || w.get_creating())
                {
                    self.request_resume(w)
                } else if restored {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fleeting_focus_change_is_not_a_visit_to_the_editor() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut activation = Activation {
            target: AfterPause::Edit,
            deadline: at(1500),
            focused_since: None,
        };
        assert!(!activation.confirmed(start, false));
        assert!(!activation.confirmed(at(16), true));
        assert!(!activation.confirmed(at(48), true));
        assert!(!activation.confirmed(at(64), false));
        assert!(!activation.confirmed(at(100), true));
        assert!(!activation.confirmed(at(149), true));
        assert!(activation.confirmed(at(150), true));
    }
}

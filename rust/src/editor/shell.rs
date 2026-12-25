//! The tray, the window's close button and starting with the computer.
use super::{App, Editor, confirm, focus};
use padrelay::tray::{self, Command, Tray};
use slint::ComponentHandle;

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub(super) struct Shell {
    pub offline: bool,
    pub tray: Option<Tray>,
    pub(super) popup: crate::popup::Popup,
    initializing: Option<Receiver<(Option<Tray>, bool)>>,
    panel_deadline: Instant,
    startup: bool,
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
            startup: false,
            status: None,
        }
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
    fn sync(&mut self, w: &App, on: bool) {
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
        let state = (on, self.startup, w.get_update_ready());
        if self.status != Some(state) {
            if let Some(tray) = &mut self.tray {
                tray.status(state.0, state.1, state.2);
            }
            self.status = Some(state);
        }
    }
    pub fn toggle_startup(&mut self, w: &App) -> Result<(), String> {
        if self.offline || !w.get_can_startup() {
            return Err("Starting with your computer isn't available here.".into());
        }
        let requested = !self.startup;
        tray::set_startup(requested)?;
        self.startup = tray::startup_enabled();
        w.set_startup(self.startup);
        if self.startup != requested {
            return Err(
                "Couldn’t verify PadRelay’s startup setting. Check your startup apps.".into(),
            );
        }
        w.set_done(
            if self.startup {
                "PadRelay starts with your computer"
            } else {
                "PadRelay starts only when you open it"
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
        if !self.shell.popup.show(title, body, corner, ms, battery)
            && let Some(tray) = &mut self.shell.tray
        {
            tray.notify(title, body);
        }
    }
    /// At sign-in PadRelay works from the tray, without opening its window.
    /// A failed start gives a notice instead and is tried again.
    pub fn login(&self) -> bool {
        !self.shell.offline
    }

    /// Write what is on screen. The page keeps saying so when that fails.
    pub(super) fn save_now(&mut self, w: &App) -> bool {
        let before = self.book.trouble.is_some();
        let saved = self.book.flush();
        if before || saved.is_err() {
            self.status(w);
        }
        match saved {
            Ok(None) => true,
            Ok(Some(warning)) => {
                w.set_hint(
                    format!("Saved, but the spare copy could not be written. {warning}").into(),
                );
                true
            }
            Err(_) => false,
        }
    }

    /// Only changes that could not be saved are worth a question.
    fn may_quit(&mut self, w: &App) -> bool {
        self.save_now(w) || {
            focus::show(w);
            let why = self.book.trouble.clone().unwrap_or_default();
            confirm(
                "Quit without your last changes?",
                &format!("PadRelay could not save your last changes. {why}\n\nQuit and lose them?"),
            )
        }
    }

    /// The close button leaves PadRelay working in the tray. Without a tray
    /// there would be no way back to a hidden window, so it quits.
    pub fn close_requested(&mut self, w: &App) -> bool {
        if self.shell.attached() {
            self.save_now(w);
            match w.hide() {
                Ok(()) => return false,
                Err(e) => eprintln!("Could not hide PadRelay. {e}"),
            }
        }
        self.may_quit(w)
    }

    pub(super) fn quit(&mut self, w: &App) -> Result<(), String> {
        if self.may_quit(w) {
            slint::quit_event_loop().map_err(|e| e.to_string())
        } else {
            Ok(())
        }
    }

    fn tray_command(&mut self, w: &App, cmd: Command) -> Result<(), String> {
        match cmd {
            Command::Power => self.command(w, "power"),
            Command::Editor => {
                self.visit(w, None);
                Ok(())
            }
            Command::Players => {
                self.visit(w, None);
                self.command(w, "players")
            }
            Command::Updates | Command::Firmware => {
                self.visit(w, None);
                self.updates_from_tray(w, cmd == Command::Firmware)
            }
            Command::Startup => self.shell.toggle_startup(w),
            #[cfg(windows)]
            Command::Session(event) => {
                self.couch.session(event);
                Ok(())
            }
            Command::Quit => self.quit(w),
        }
    }

    /// Launching the desktop shortcut again opens the running PadRelay.
    pub fn activate(&mut self, w: &App, instance: &crate::instance::Instance) {
        if instance.quit_requested() {
            // Setup is replacing PadRelay's files. Never lose changes for it.
            if self.save_now(w) {
                // Returning from the event loop drops the relay child too.
                let _ = slint::quit_event_loop();
            } else {
                focus::show(w);
                w.set_hint("Setup is waiting, but your last changes could not be saved. Fix that, then choose Try again in Setup.".into());
            }
            return;
        }
        if instance.requested() {
            self.visit(w, None);
        }
    }

    pub(super) fn shell_tick(&mut self, w: &App) {
        self.shell.ready(w);
        while let Some(cmd) = self.shell.tray.as_mut().and_then(Tray::poll) {
            if let Err(e) = self.tray_command(w, cmd) {
                focus::show(w);
                w.set_hint(e.into());
            }
        }
        self.shell.sync(w, self.route.on());
        // On desktops without a panel, or when the panel goes away, leave a
        // taskbar entry. A second shortcut launch can always reach the editor.
        if !w.window().is_visible()
            && !self.shell.offline
            && (self.shell.initializing.is_none() || Instant::now() >= self.shell.panel_deadline)
            && !w.get_has_tray()
            && focus::ensure_visible(w)
        {
            w.window().set_minimized(true);
        }
    }
}

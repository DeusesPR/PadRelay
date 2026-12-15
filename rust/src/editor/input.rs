//! Change controller ownership without restarting the editor or touching
//! Steam's files. A released controller must stay released on minimize.
use super::{App, Client, Editor, Snapshot};
use padrelay::{calibration::Calibration, input::Source};
use std::thread::{self, JoinHandle};

type Started = Result<Option<Client>, String>;

pub(super) struct Route {
    source: Option<Source>,
    change: Option<JoinHandle<Started>>,
}

impl Route {
    pub(super) fn new(source: Source) -> Self {
        Self {
            source: Some(source),
            change: None,
        }
    }

    pub(super) fn session(&self, offline: bool) -> padrelay::health::Session {
        use padrelay::health::Session;
        if offline {
            Session::Offline
        } else {
            self.source.map_or(Session::Released, Session::Reader)
        }
    }

    pub(super) fn steam(&self) -> bool {
        self.source == Some(Source::Steam)
    }
}

impl Drop for Route {
    fn drop(&mut self) {
        // Quit during a hand-off must still wait for the outgoing helper to
        // release held keys, remove endpoints, and close the controller.
        if let Some(job) = self.change.take() {
            let _ = job.join();
        }
    }
}

impl Editor {
    pub(super) fn calibration(&self) -> Calibration {
        // Steam has already applied the physical controller's calibration.
        if self.route.steam() {
            Calibration::default()
        } else {
            self.book.library.calibration[self.slot]
        }
    }

    pub(super) fn input_status(&self, w: &App) {
        w.set_input_mode(match self.route.source {
            Some(Source::Direct) => 0,
            Some(Source::Steam) => 1,
            None => 2,
        });
        w.set_input_offline(self.shell.offline);
        w.set_input_busy(self.route.change.is_some());
        w.set_input_running(self.client.is_some());
    }

    pub(super) fn show_input(&self, w: &App) {
        w.set_capturing(false);
        w.set_listening(false);
        w.set_page("input".into());
        w.set_hint(if self.route.change.is_some() {
            "Waiting for the previous connection to close.".into()
        } else if self.route.steam() || self.route.source.is_none() {
            "You can switch back without starting Steam.".into()
        } else if !self.shell.offline && self.client.is_none() {
            "Select “Use PadRelay input” to reconnect.".into()
        } else {
            "Use Test to check the controls before playing.".into()
        });
    }

    pub(super) fn show_advanced_input(&self, w: &App) {
        w.set_input_path(
            std::env::current_exe()
                .ok()
                .and_then(|p| p.into_os_string().into_string().ok())
                .unwrap_or_default()
                .into(),
        );
        w.set_page("input-advanced".into());
        w.set_hint("Optional sources apply only to this session.".into());
    }

    pub(super) fn input_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if self.shell.offline
            || self.route.change.is_some()
            || !(w.get_page() == "input-advanced"
                || (w.get_page() == "input" && cmd == "input-direct"))
            || w.get_playing()
            || self.opening
        {
            return Ok(());
        }
        let selected = match cmd {
            "input-direct" => Some(Source::Direct),
            "input-steam" => Some(Source::Steam),
            "input-release" => None,
            _ => return Ok(()),
        };
        if self.route.source == selected && (selected.is_none() || self.client.is_some()) {
            return Ok(());
        }
        let current = self.client.take();
        self.route.source = selected;
        // Never run both readers concurrently. Driver shutdown can take a
        // moment, so keep that wait off the UI thread.
        let change = thread::Builder::new()
            .name("padrelay-input".into())
            .spawn(move || {
                drop(current);
                selected.map(Client::new).transpose()
            });
        self.message = None;
        self.snapshot = Snapshot::default();
        self.return_buttons = 0;
        self.physical = 0;
        if w.get_testing() {
            self.restart(w);
        } else {
            self.live.clear(w);
            self.map(w);
        }
        self.route.change = change.ok();
        self.status(w);
        self.refresh_alerts(w);
        self.diagnostic_tick(w);
        if self.route.change.is_none() {
            return Err("Could not switch controller input. Choose a source to retry.".into());
        }
        w.set_hint("Releasing the previous controller connection…".into());
        Ok(())
    }

    pub(super) fn retire_input(&mut self) {
        if let Some(client) = self.client.take() {
            // Keep the UI usable during the helper's bounded shutdown wait.
            // Serializing with route changes prevents two live pad readers.
            self.route.change = thread::Builder::new()
                .name("padrelay-disconnect".into())
                .spawn(move || {
                    drop(client);
                    Ok(None)
                })
                .ok();
        }
    }

    pub(super) fn input_tick(&mut self, w: &App) {
        if !self
            .route
            .change
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            return;
        }
        let result = self.route.change.take().unwrap().join();
        let hint = match result {
            Ok(Ok(None)) if self.route.source.is_some() => {
                // An interrupted helper has finished releasing its devices.
                // Keep the reason and retry guidance already on screen.
                self.status(w);
                return;
            }
            Ok(Ok(client)) => {
                self.client = client;
                self.sync_sound_cues(w);
                match self.route.source {
                    Some(Source::Direct) => {
                        "PadRelay input selected. Connect your Steam Controller.".into()
                    }
                    Some(Source::Steam) => {
                        "Waiting for Steam. Choose PadRelay input to play without it.".into()
                    }
                    None => {
                        "Controllers released. You can keep editing and testing offline.".into()
                    }
                }
            }
            Ok(Err(e)) => e,
            Err(_) => "Controller input was interrupted. Choose a source to retry.".into(),
        };
        w.set_hint(hint.into());
        self.status(w);
    }
}

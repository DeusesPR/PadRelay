//! Change controller ownership without restarting the editor or touching
//! Steam's files. A released controller must stay released on minimize.
use super::{App, Client, Editor, Request, Snapshot};
use padrelay::{calibration::Calibration, game_launch, input::Source, relay::OutputReport};
use std::{
    path::PathBuf,
    process::Command,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Started = Result<Option<Client>, String>;

pub(super) struct Route {
    source: Option<Source>,
    change: Option<JoinHandle<Started>>,
    picked: Option<PathBuf>,
    launch: Option<GameStart>,
    ticket: u32,
}

struct GameStart {
    command: Command,
    controllers: [Option<u32>; 4],
    check: Instant,
    deadline: Instant,
    ready: bool,
}

impl Route {
    pub(super) fn protection(&self, w: &App, status: [padrelay::input::Protection; 4]) {
        use padrelay::input::Protection::*;
        let mut protected = 0;
        let mut missed = Vec::new();
        for (i, state) in status.into_iter().enumerate() {
            match state {
                Active => protected += 1,
                Busy | Unavailable => missed.push((i + 1).to_string()),
                _ => {}
            }
        }
        let mut help = "";
        let text = if !missed.is_empty() {
            let pads = if missed.len() == 1 { "Pad" } else { "Pads" };
            let busy = status.contains(&Busy) && !status.contains(&Unavailable);
            let reason = if busy {
                "already in use"
            } else {
                "protection unavailable"
            };
            help = if busy {
                "Close other apps using this pad, choose Play again and reopen the game."
            } else if cfg!(target_os = "linux") {
                "Open Tools → Check setup for controller access. If needed, select only Xbox in the game."
            } else {
                "Select only Xbox in the game or try one of the launch options below."
            };
            format!("Last session · {pads} {} · {reason}", missed.join(", "))
        } else if protected > 0 && !status.contains(&Starting) {
            format!(
                "Last session · {protected} {} protected",
                if protected == 1 { "pad" } else { "pads" }
            )
        } else {
            String::new()
        };
        w.set_protection_status(text.into());
        w.set_protection_help(help.into());
    }

    pub(super) fn new(source: Source) -> Self {
        Self {
            source: Some(source),
            change: None,
            picked: None,
            launch: None,
            ticket: u32::MAX,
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

    pub(super) fn launching(&self) -> bool {
        self.launch.is_some()
    }

    pub(super) fn cancel_launch(&mut self) {
        self.launch = None;
    }

    #[cfg(windows)]
    pub(super) fn drain_change(&mut self) {
        if let Some(job) = self.change.take() {
            let _ = job.join();
        }
    }

    pub(super) fn game_output(&mut self, ticket: u32, report: &OutputReport) {
        if ticket == self.ticket
            && let Some(start) = &mut self.launch
        {
            start.ready = start.outputs_ready(report);
        }
    }
}

impl GameStart {
    fn outputs_ready(&self, report: &OutputReport) -> bool {
        report.playing
            && report.connected.contains(&true)
            && report.connected == self.controllers.map(|id| id.is_some())
            && (0..4).all(|i| !report.connected[i] || (report.ready[i] && !report.pads[i].retrying))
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

    pub(super) fn show_game_launch(&self, w: &App) {
        w.set_page("double-input".into());
        match game_launch::steam_option() {
            Ok(option) => {
                w.set_game_option(option.into());
                w.set_hint("If the game is open, restart it after choosing Play.".into());
            }
            Err(error) => {
                w.set_game_option("".into());
                w.set_hint(error.into());
            }
        }
    }

    pub(super) fn game_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if self.shell.offline
            || self.route.change.is_some()
            || self.route.source != Some(Source::Direct)
            || self.client.is_none()
        {
            return Err("Select PadRelay input before launching a game.".into());
        }
        if cmd == "choose-launch" {
            if let Some(path) = Self::choose_executable(w)? {
                game_launch::selected(&path)?;
                let name = path.file_name().ok_or("Select a game executable.")?;
                w.set_game_file(name.to_string_lossy().as_ref().into());
                self.route.picked = Some(path);
                w.set_hint("Only this launch uses the game filter.".into());
            }
            return Ok(());
        }
        let path = self.route.picked.as_deref().ok_or("Choose a game first.")?;
        let command = game_launch::selected(path)?;
        self.save_controls(w, true)?;
        let now = Instant::now();
        self.route.ticket = self.route.ticket.wrapping_sub(1);
        self.route.launch = Some(GameStart {
            command,
            controllers: self.snapshot.ids,
            check: now,
            deadline: now + Duration::from_secs(10),
            ready: false,
        });
        Ok(())
    }

    // Started confirms the control layout, not that the OS has attached the
    // virtual gamepads. A game that only scans at startup must wait for both.
    pub(super) fn launch_tick(&mut self, w: &App) {
        if self.opening || self.shell.activating() {
            self.route.cancel_launch();
            return;
        }
        let Some(start) = &mut self.route.launch else {
            return;
        };
        let now = Instant::now();
        let message = if start.controllers != self.snapshot.ids {
            "Controllers changed. Check your connection and try again."
        } else if now >= start.deadline {
            "Xbox controller unavailable. Open Check setup."
        } else if !start.ready {
            if now < start.check {
                return;
            }
            start.check = now + Duration::from_millis(100);
            if self.send(Request::CheckOutput(self.route.ticket)).is_ok() {
                return;
            }
            "Controller input stopped. Reconnect and try again."
        } else {
            if let Ok(child) = start.command.spawn() {
                self.route.cancel_launch();
                // Windows drops the process handle. On Unix wait off the UI
                // thread to reap the game without tying it to editor shutdown.
                #[cfg(unix)]
                thread::spawn(move || {
                    let mut child = child;
                    let _ = child.wait();
                });
                #[cfg(not(unix))]
                drop(child);
                return;
            }
            "Check the game file or use its launcher."
        };
        self.route.cancel_launch();
        self.notify("PadRelay · Game didn't open", message, 0, 4500, false);
        super::focus::show(w);
        w.set_hint(format!("Game didn't open. {message}").into());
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
        self.pointer = Default::default();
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
        self.pointer = Default::default();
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

    #[cfg(windows)]
    pub(super) fn reconnect_input(&mut self, w: &App) {
        if self.shell.offline || self.client.is_some() || self.route.change.is_some() {
            return;
        }
        let Some(source) = self.route.source else {
            return;
        };
        self.route.change = thread::Builder::new()
            .name("padrelay-input".into())
            .spawn(move || Client::new(source).map(Some))
            .ok();
        self.status(w);
        self.refresh_alerts(w);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_waits_for_every_output_and_rejects_stale_replies() {
        let mut route = Route::new(Source::Direct);
        let now = Instant::now();
        route.launch = Some(GameStart {
            command: Command::new("never-executed"),
            controllers: [Some(5), None, Some(11), None],
            check: now,
            deadline: now + Duration::from_secs(10),
            ready: false,
        });
        let both = [true, false, true, false];
        let mut report = OutputReport {
            playing: true,
            connected: both,
            ready: both,
            ..Default::default()
        };
        let ready = |r: &Route| r.launch.as_ref().unwrap().ready;
        let ticket = route.ticket;
        route.game_output(ticket - 1, &report);
        assert!(!ready(&route));
        report.playing = false;
        route.game_output(ticket, &report);
        assert!(!ready(&route));
        report.playing = true;
        report.connected[2] = false;
        route.game_output(ticket, &report);
        assert!(!ready(&route));
        report.connected[2] = true;
        report.ready[2] = false;
        route.game_output(ticket, &report);
        assert!(!ready(&route));
        report.ready[2] = true;
        report.pads[2].retrying = true;
        route.game_output(ticket, &report);
        assert!(!ready(&route));
        report.pads[2].retrying = false;
        route.game_output(ticket, &report);
        assert!(ready(&route));
        route.cancel_launch();
        route.game_output(ticket, &report);
        assert!(!route.launching());
    }
}

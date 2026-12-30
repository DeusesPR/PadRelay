//! One switch decides who has the controller. While it is on, games get it
//! whenever PadRelay is not in front, and the relay pauses while it is. Off
//! closes the relay, so Steam and other apps can use the controller.
use super::{App, Editor, Matching, Request, focus};
use padrelay::{
    profiles::Library,
    relay::{Choices, EditorShortcut, InputStatus, OutputReport, Snapshot},
};
use slint::ComponentHandle;
use std::time::{Duration, Instant};

// Fullscreen games sometimes take the focus back while PadRelay is still
// opening, so wait for a short, continuous visit. Leaving waits a little
// longer: Alt+Tab passes over windows that nobody chose.
const ARRIVE: Duration = Duration::from_millis(50);
const LEAVE: Duration = Duration::from_millis(90);
/// The window needs a moment to come forward when PadRelay starts.
const OPENING: Duration = Duration::from_secs(2);
const ASK: Duration = Duration::from_millis(1500);
/// How long a failed start waits before it is tried again.
const RETRY: Duration = Duration::from_secs(10);
/// Virtual controllers need a moment to reach the games.
const OUTPUT: Duration = Duration::from_secs(3);
/// Alt+Tab can show other windows between the game and PadRelay.
const JUST_PLAYED: Duration = Duration::from_secs(5);
const CARD_MS: u32 = 2400;
/// How often to look whether the game behind PadRelay has closed.
const CLOSED: Duration = Duration::from_secs(2);

/// Whether PadRelay is in front, without the flicker of a switch.
struct Front {
    here: bool,
    turning: Option<Instant>,
    opening: Option<Instant>,
}

impl Front {
    fn new(here: bool, now: Instant) -> Self {
        Self {
            here,
            turning: None,
            opening: here.then_some(now + OPENING),
        }
    }
    /// True when it changed. `None` keeps the last answer: one of PadRelay's
    /// own dialogs is open, or Windows is between two windows.
    fn update(&mut self, now: Instant, seen: Option<bool>) -> bool {
        if seen == Some(true) || self.opening.is_some_and(|end| now >= end) {
            self.opening = None;
        }
        let Some(seen) = seen.filter(|&s| s != self.here && self.opening.is_none()) else {
            self.turning = None;
            return false;
        };
        let since = *self.turning.get_or_insert(now);
        if now.saturating_duration_since(since) < if seen { ARRIVE } else { LEAVE } {
            return false;
        }
        self.here = seen;
        self.turning = None;
        true
    }
}

/// PadRelay asked to come forward, perhaps for the button that opens it.
struct Visit {
    shortcut: Option<EditorShortcut>,
    deadline: Instant,
}

struct Behind {
    process: u32,
    name: String,
    checked: Instant,
}

pub(super) struct Presence {
    front: Front,
    visit: Option<Visit>,
    /// The relay sends presses to the game right now.
    pub playing: bool,
    /// The file the relay loaded. Its game numbers belong to this library.
    pub(super) played: Library,
    retry: Option<Instant>,
    told: bool,
    /// The last game that got the controller, and since when it has not.
    game: usize,
    left_game: Option<Instant>,
    /// The game that is still open behind PadRelay, by name.
    behind: Option<Behind>,
    shown: usize,
    check: Option<Instant>,
    ticket: u32,
    /// Controllers that games could not see.
    pub blind: [bool; 4],
    pub xbox_only: [bool; 4],
    last_output_alert: Option<Instant>,
    serial: u32,
    watch: Option<u32>,
}

impl Presence {
    pub fn new(here: bool) -> Self {
        Self {
            front: Front::new(here, Instant::now()),
            visit: None,
            playing: false,
            played: Library::default(),
            retry: None,
            told: false,
            game: 0,
            left_game: None,
            behind: None,
            shown: 0,
            check: None,
            ticket: 0x4000_0000,
            blind: [false; 4],
            xbox_only: [false; 4],
            last_output_alert: None,
            serial: 0,
            watch: None,
        }
    }
    pub fn here(&self) -> bool {
        self.front.here
    }
    pub fn visiting(&self) -> bool {
        self.visit.is_some()
    }
    /// The game that waits while PadRelay is in front.
    pub fn behind(&self) -> &str {
        self.behind.as_ref().map_or("", |b| &b.name)
    }
    /// Try again right away, after something that may have caused it changed.
    pub fn forgive(&mut self) {
        self.retry = None;
        self.told = false;
    }
    pub(super) fn retry_output(&mut self) {
        self.forgive();
        self.ticket = self.ticket.wrapping_add(1);
        // An attempt is not confirmation that Windows has a controller.
        if self.blind.contains(&true) {
            self.check = Some(Instant::now() + Duration::from_millis(300));
        }
    }
    pub(super) fn controllers_changed(&mut self, previous: &Snapshot, current: &Snapshot) {
        self.forgive();
        self.ticket = self.ticket.wrapping_add(1);
        for (i, blind) in self.blind.iter_mut().enumerate() {
            if previous.ids[i] != current.ids[i] {
                *blind = false;
            }
        }
        self.check = (self.playing && current.ids.iter().any(Option::is_some))
            .then(|| Instant::now() + OUTPUT);
    }
    /// Setup or a closed relay ended everything that was going on.
    pub fn stopped(&mut self) {
        self.playing = false;
        self.check = None;
        self.watch = None;
        self.visit = None;
        self.retry = Some(Instant::now() + RETRY);
    }
    fn output(&mut self, ticket: u32, report: &OutputReport) {
        if ticket != self.ticket {
            return;
        }
        if report.playing {
            self.blind = std::array::from_fn(|i| {
                report.connected[i] && (!report.ready[i] || report.pads[i].retrying)
            });
        } else if self.check.is_some() {
            // While editing, only confirm recovery of a previously missing pad.
            for (i, blind) in self.blind.iter_mut().enumerate() {
                if report.connected[i] && report.ready[i] && !report.pads[i].retrying {
                    *blind = false;
                }
            }
            if !self.blind.contains(&true) {
                self.check = None;
            }
        }
    }
}

/// What the overview shows when the player comes back.
fn returning(automatic: usize, last: usize, left: Option<Instant>, now: Instant) -> usize {
    if automatic != 0 {
        automatic
    } else if left.is_some_and(|at| now.saturating_duration_since(at) < JUST_PLAYED) {
        last
    } else {
        0
    }
}

impl Editor {
    /// Whether games should have the controller at this moment.
    fn wanted(&self, w: &App) -> bool {
        self.route.on()
            && (self.route.launching() || !self.presence.here())
            // Steam needs the controller until its own controls are in use.
            && (self.route.steam()
                || !matches!(w.get_page().as_str(), "input-advanced" | "steam-tutorial"))
    }

    /// The relay may still have an older file than the screen.
    pub(super) fn choices(&self) -> Choices {
        self.players.resolve().map(|n| {
            self.presence
                .played
                .corresponding(&self.book.library, n)
                .unwrap_or(0)
        })
    }
    pub(super) fn game_here(&self, played: usize) -> usize {
        self.book
            .library
            .corresponding(&self.presence.played, played)
            .unwrap_or(0)
    }

    pub(super) fn play(&mut self, w: &App) -> Result<(), String> {
        // If saving fails, the game gets the last controls that were saved.
        self.save_now(w);
        self.presence.played = self.book.saved.clone();
        self.send(Request::PlayWithEditor(
            self.choices(),
            self.book.store.revision(),
            self.presence.xbox_only,
        ))?;
        let game = self
            .presence
            .played
            .corresponding(&self.book.library, self.players.automatic)
            .unwrap_or(0);
        self.players.matcher = Matching::start(&self.presence.played, game);
        self.opening = true;
        Ok(())
    }

    pub(super) fn presence_tick(&mut self, w: &App) {
        let now = Instant::now();
        let seen = if !w.window().is_visible() || w.window().is_minimized() {
            Some(false)
        } else {
            match focus::editor_focus(w) {
                Some(true) => focus::ready(w).then_some(true),
                other => other,
            }
        };
        if self.presence.front.update(now, seen) {
            if self.presence.here() {
                self.arrived(w);
            } else {
                self.left(w);
            }
            self.status(w);
        }
        self.visit_tick(w, now);
        if self.shell.offline || self.opening {
            return;
        }
        let waiting = self.presence.retry.is_some_and(|at| now < at);
        if self.client.is_none() {
            if self.route.on() && !self.route.changing() && !waiting {
                self.presence.retry = Some(now + RETRY);
                self.reconnect_input(w);
            }
            return;
        }
        let wanted = self.wanted(w);
        if wanted != self.presence.playing && !(wanted && waiting) {
            let sent = if wanted {
                self.play(w)
            } else {
                self.send(Request::Pause).map(|()| self.opening = true)
            };
            if let Err(e) = sent {
                self.play_failed(w, e);
            }
        } else if self.presence.check.is_some_and(|at| now >= at) {
            // A slow attach can finish after the first check. A driver can
            // also drop and recover without the physical controller changing.
            self.presence.check = self
                .snapshot
                .ids
                .iter()
                .any(Option::is_some)
                .then_some(now + OUTPUT);
            self.presence.ticket = self.presence.ticket.wrapping_add(1);
            let _ = self.send(Request::CheckOutput(self.presence.ticket));
        }
    }

    fn arrived(&mut self, w: &App) {
        self.presence.forgive();
        // What kept the last change from saving may be gone by now.
        self.save_now(w);
        if self.presence.watch.take().is_some() {
            let _ = self.send(Request::WatchUse(None));
        }
    }

    /// Nothing may keep listening to the controller behind a game.
    fn left(&mut self, w: &App) {
        self.save_now(w);
        w.set_listening(false);
        w.set_capturing(false);
        w.set_couch(false);
        if w.get_cal_running() {
            self.calibration_tab(w, w.get_cal_tab());
        }
        if w.get_testing()
            && let Err(e) = self.command(w, "edit")
        {
            w.set_hint(e.into());
        }
        if self.client.is_some() {
            let ticket = self.presence.serial.wrapping_add(1);
            self.presence.serial = ticket;
            if self.send(Request::WatchUse(Some(ticket))).is_ok() {
                self.presence.watch = Some(ticket);
            }
        }
    }

    /// The taskbar, the tray, a second launch and the controller all ask the
    /// same way. The game keeps the controller until PadRelay is in front.
    pub(super) fn visit(&mut self, w: &App, shortcut: Option<EditorShortcut>) {
        self.presence.visit = Some(Visit {
            shortcut,
            deadline: Instant::now() + ASK,
        });
        focus::show(w);
        w.window().request_redraw();
    }

    fn visit_tick(&mut self, w: &App, now: Instant) {
        let Some(visit) = &self.presence.visit else {
            return;
        };
        if self.presence.here() {
            // The relay's answer still needs to know which button it was.
            if visit.shortcut.is_none() || !(self.presence.playing || self.opening) {
                self.presence.visit = None;
            }
        } else if now >= visit.deadline {
            // A game or the desktop may refuse. Don't fight it for the focus.
            self.presence.visit = None;
            self.game_window = Default::default();
            if self.presence.playing {
                w.window().set_minimized(true);
                self.notify(
                    "PadRelay · Still playing",
                    "Alt+Tab to PadRelay to change controls",
                    0,
                    3000,
                    false,
                );
            }
        }
    }

    pub(super) fn open_from_controller(&mut self, w: &App, shortcut: EditorShortcut) {
        if !self.presence.playing || self.opening || shortcut.player >= self.snapshot.ids.len() {
            return;
        }
        if let Some(visit) = &self.presence.visit {
            if visit
                .shortcut
                .is_some_and(|s| (s.player, s.id) == (shortcut.player, shortcut.id))
            {
                // A second press calls off a slow switch.
                self.presence.visit = None;
                self.game_window = Default::default();
                w.window().set_minimized(true);
            }
            return;
        }
        self.game_window.remember();
        self.visit(w, Some(shortcut));
    }

    /// The button that opened PadRelay also goes back to the game.
    pub(super) fn back_to_game(&mut self, w: &App) {
        self.way_back = None;
        self.game_window.resume();
        w.window().set_minimized(true);
    }

    pub(super) fn play_started(&mut self, w: &App) {
        self.opening = false;
        self.presence.playing = true;
        self.presence.check = Some(Instant::now() + OUTPUT);
        self.way_back = None;
        w.set_trouble("".into());
    }

    pub(super) fn play_paused(&mut self, w: &App, layers: [usize; 4], state: &Snapshot) {
        let asked = std::mem::take(&mut self.opening);
        self.route.cancel_launch();
        self.pointer = Default::default();
        self.presence.playing = false;
        self.presence.check = None;
        self.players.matcher = None;
        if !asked {
            // The relay stopped on its own and says why in the next notice.
            self.presence.retry = Some(Instant::now() + RETRY);
        }
        let shortcut = self
            .presence
            .visit
            .take_if(|_| self.presence.front.here)
            .and_then(|v| v.shortcut);
        let overview = w.get_page().is_empty()
            && !(w.get_details() || w.get_creating() || w.get_tuning() || w.get_testing());
        self.way_back = None;
        if let Some(s) = shortcut {
            self.slot = s.player.min(3);
            let game = self.game_here(s.profile);
            if overview || game != self.book.current {
                self.show_game(w, game, s.layer);
            }
            // Use the binding that opened PadRelay, even if it changed since.
            if state.ids[self.slot] == Some(s.id)
                && let Some(played) = self.presence.played.profile(s.profile)
            {
                let back = played.layout.return_buttons(s.layer);
                self.way_back =
                    (back != 0 && w.get_page() != "cal").then_some((self.slot, s.id, back));
            }
        } else if self.presence.here() {
            self.game_window = Default::default();
            let game = returning(
                self.players.automatic,
                self.presence.game,
                self.presence.left_game,
                Instant::now(),
            );
            if game != 0 && game != self.presence.shown && overview {
                self.show_game(w, game, layers[self.slot]);
            }
            self.presence.shown = game;
        }
        self.physical = state.frames[self.slot].map_or(0, |f| self.captured(&f, 0));
        self.refresh(w);
        self.status(w);
        if self.way_back.is_some() && self.presence.here() {
            w.set_hint("Press the same button again to go back to the game.".into());
        }
    }

    fn show_game(&mut self, w: &App, game: usize, layer: usize) {
        self.book.current = game;
        self.layer = layer.min(self.book.profile().layout.layer_count() - 1);
        self.close_panel(w);
        self.restart(w);
    }

    /// The controls stay on screen, and a game in front keeps the focus.
    pub(super) fn play_failed(&mut self, w: &App, message: String) {
        self.opening = false;
        self.presence.playing = false;
        self.presence.check = None;
        self.presence.retry = Some(Instant::now() + RETRY);
        self.players.matcher = None;
        if !self.presence.here() && !std::mem::replace(&mut self.presence.told, true) {
            self.notify(
                "PadRelay isn't working",
                "Open PadRelay to see why",
                0,
                3500,
                false,
            );
        }
        w.set_trouble(message.into());
        self.status(w);
    }

    /// Follow the game in front. The other players keep their own choice.
    pub(super) fn follow_games(&mut self, w: &App) {
        if !self.presence.playing {
            return;
        }
        let Some(next) = self.players.matcher.as_ref().and_then(Matching::latest) else {
            return;
        };
        let next = self.game_here(next);
        if next == 0 {
            self.presence.left_game = Some(Instant::now());
        } else {
            self.presence.game = next;
            self.presence.left_game = None;
            // shortcut: only Windows says which process is in front. Elsewhere
            // PadRelay doesn't name the game behind it, until matching can.
            #[cfg(windows)]
            {
                self.presence.behind = padrelay::games::foreground_pid().map(|process| Behind {
                    process,
                    name: self.book.library.title(next).to_owned(),
                    checked: Instant::now(),
                });
            }
        }
        self.players.automatic = next;
        if let Err(e) = self.sync_choices() {
            w.set_hint(e.into());
        }
        self.refresh_library(w);
    }

    /// Forget the game once it has closed.
    pub(super) fn behind_tick(&mut self, w: &App) {
        let now = Instant::now();
        let Some(game) = &mut self.presence.behind else {
            return;
        };
        if now.saturating_duration_since(game.checked) < CLOSED {
            return;
        }
        game.checked = now;
        #[cfg(windows)]
        let open = padrelay::games::process_open(game.process);
        #[cfg(not(windows))]
        let open = game.process != 0;
        if !open {
            self.presence.behind = None;
            self.status(w);
            self.refresh_games(w);
        }
    }

    pub(super) fn output_seen(&mut self, w: &App, ticket: u32, report: &OutputReport) {
        let missing = self.presence.blind.contains(&true);
        self.presence.output(ticket, report);
        if report.playing
            && !self.presence.here()
            && !missing
            && self.presence.blind.contains(&true)
            && self
                .presence
                .last_output_alert
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
        {
            self.presence.last_output_alert = Some(Instant::now());
            self.notify(
                "PadRelay · Xbox input unavailable",
                "Open Controls and choose Try again",
                0,
                CARD_MS,
                false,
            );
        }
        self.status(w);
    }

    /// The first press behind another window explains why nothing happens.
    pub(super) fn first_use(&mut self, w: &App, ticket: u32, status: InputStatus) {
        if self.presence.watch != Some(ticket) {
            return;
        }
        self.presence.watch = None;
        if self.presence.here() {
            return;
        }
        let (title, text) = match status {
            InputStatus::Playing => return,
            InputStatus::Paused
                if matches!(w.get_page().as_str(), "input-advanced" | "steam-tutorial") =>
            {
                (
                    "PadRelay · Steam setup is open",
                    "Close it in PadRelay to play",
                )
            }
            // A start that failed has already said so.
            InputStatus::Paused => return,
            // The first press often arrives during a normal attach. Only alert if it stays missing.
            InputStatus::Starting => return,
            InputStatus::Unavailable => (
                "PadRelay · Games can't see your controller",
                "Open PadRelay to fix it",
            ),
            InputStatus::DesktopBlocked => (
                "PadRelay · Keyboard and mouse blocked",
                "Open PadRelay to fix it",
            ),
        };
        self.notify(title, text, 0, CARD_MS, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glance_is_not_a_visit_and_own_dialogs_change_nothing() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        // Started at sign-in, with a game in front.
        let mut front = Front::new(false, start);
        assert!(!front.update(at(0), Some(false)));
        assert!(!front.update(at(16), Some(true)));
        assert!(!front.update(at(48), Some(false)));
        assert!(!front.update(at(64), Some(true)));
        assert!(!front.update(at(113), Some(true)));
        assert!(front.update(at(114), Some(true)) && front.here);
        // A file picker can stay open for as long as it takes.
        assert!(!front.update(at(200), None));
        assert!(!front.update(at(9000), None) && front.here);
        assert!(!front.update(at(9001), Some(false)));
        assert!(!front.update(at(9050), None));
        assert!(!front.update(at(9100), Some(false)));
        assert!(!front.update(at(9189), Some(false)));
        assert!(front.update(at(9190), Some(false)) && !front.here);
        assert!(!front.update(at(9999), Some(false)));
    }

    #[test]
    fn a_new_window_gets_time_to_come_forward_but_not_forever() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut front = Front::new(true, start);
        assert!(!front.update(at(500), Some(false)));
        assert!(!front.update(at(1900), Some(false)) && front.here);
        // Started minimized, or behind a game that kept the focus.
        assert!(!front.update(at(2000), Some(false)));
        assert!(front.update(at(2090), Some(false)) && !front.here);
        let mut front = Front::new(true, start);
        assert!(!front.update(at(300), Some(true)));
        assert!(!front.update(at(400), Some(false)));
        assert!(front.update(at(490), Some(false)) && !front.here);
    }

    #[test]
    fn coming_back_shows_the_game_that_was_just_played() {
        let now = Instant::now();
        let ago = |ms| now.checked_sub(Duration::from_millis(ms));
        assert_eq!(returning(2, 1, None, now), 2);
        assert_eq!(returning(0, 1, ago(400), now), 1);
        assert_eq!(returning(0, 1, ago(9000), now), 0);
        assert_eq!(returning(0, 0, None, now), 0);
    }

    #[test]
    fn a_pad_powered_on_in_game_gets_a_fresh_output_check() {
        let mut p = Presence::new(false);
        p.playing = true;
        let empty = Snapshot::default();
        let mut pad = empty;
        pad.ids[0] = Some(11);
        p.controllers_changed(&empty, &pad);
        assert!(p.check.is_some());
        let ticket = p.ticket;
        let report = OutputReport {
            playing: true,
            connected: [true, false, false, false],
            ..Default::default()
        };
        p.output(ticket, &report);
        assert!(p.blind[0]);
        p.playing = false;
        p.retry_output();
        let recovered = OutputReport {
            connected: report.connected,
            ready: [true, false, false, false],
            ..Default::default()
        };
        p.output(ticket, &recovered);
        assert!(p.blind[0]);
        p.output(p.ticket, &recovered);
        assert!(!p.blind[0] && p.check.is_none());
        p.playing = true;
        let ticket = p.ticket;
        p.output(ticket, &report);
        assert!(p.blind[0]);
        p.controllers_changed(&pad, &empty);
        assert!(p.check.is_none());
        p.controllers_changed(&empty, &pad);
        p.output(ticket, &report);
        assert!(!p.blind[0]);
    }

    #[test]
    fn only_the_newest_report_says_which_controllers_games_miss() {
        let mut p = Presence::new(false);
        let mut report = OutputReport {
            playing: true,
            connected: [true, true, false, false],
            ready: [true, false, false, false],
            ..Default::default()
        };
        p.output(p.ticket.wrapping_add(1), &report);
        assert_eq!(p.blind, [false; 4]);
        p.output(p.ticket, &report);
        assert_eq!(p.blind, [false, true, false, false]);
        report.playing = false;
        report.ready[1] = true;
        p.output(p.ticket, &report);
        assert!(p.blind[1]);
        report.playing = true;
        p.output(p.ticket, &report);
        assert_eq!(p.blind, [false; 4]);
    }
}

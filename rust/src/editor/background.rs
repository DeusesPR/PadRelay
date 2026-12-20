//! Follow a deliberate switch out of Edit. A background play session keeps
//! the current inspector mounted and the uncommitted layout in the editor.
//! The relay only receives the revision and indices of saved profiles.
use super::{App, Editor, Matching, Request, focus};
use crate::popup::Pointer;
use padrelay::relay::{InputStatus, Snapshot};
use slint::{ComponentHandle, SharedString};
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(90);
const HINT_MS: u32 = 2400;
const RESUME_MS: u32 = 6000;

#[derive(Default)]
struct Focus {
    seen: bool,
    lost: Option<Instant>,
    away: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Leave,
    Return,
}

impl Focus {
    fn update(&mut self, now: Instant, active: Option<bool>) -> Option<Change> {
        match active {
            Some(true) => {
                self.seen = true;
                self.lost = None;
                std::mem::take(&mut self.away).then_some(Change::Return)
            }
            Some(false) if self.seen && !self.away => {
                let start = *self.lost.get_or_insert(now);
                if now.saturating_duration_since(start) >= SETTLE {
                    self.away = true;
                    self.seen = false;
                    Some(Change::Leave)
                } else {
                    None
                }
            }
            _ => {
                self.lost = None;
                None
            }
        }
    }
}

struct View {
    profile: usize,
    layer: usize,
    page: SharedString,
    automatic: bool,
}

/// Require the same controller to aim, press R2, then release it to neutral.
/// A trigger that opened the reminder or was already held cannot confirm.
#[derive(Default)]
struct ReminderPad {
    owner: Option<u32>,
    armed: bool,
    cursor: Pointer,
}

impl ReminderPad {
    fn update(&mut self, state: &Snapshot) -> Option<Pointer> {
        if self.cursor == Pointer::Click {
            return None;
        }
        let touch = state.ids.iter().zip(&state.frames).find_map(|(id, frame)| {
            let id = (*id)?;
            if self.owner.is_some_and(|owner| owner != id) {
                return None;
            }
            let frame = frame.as_ref()?;
            let (x, y) = frame.pads[1]?;
            (x.is_finite() && y.is_finite()).then_some((id, x, y, frame.axes[5]))
        });
        let next = if let Some((id, x, y, trigger)) = touch {
            self.owner = Some(id);
            let pressed = matches!(self.cursor, Pointer::Point { down: true, .. });
            if pressed && trigger <= 1000 {
                Pointer::Click
            } else {
                self.armed |= trigger <= 1000;
                Pointer::Point {
                    x: (x * 255.0).round() as u8,
                    y: (y * 255.0).round() as u8,
                    down: pressed || (self.armed && trigger >= 16_384),
                }
            }
        } else {
            self.owner = None;
            self.armed = false;
            Pointer::Hidden
        };
        (std::mem::replace(&mut self.cursor, next) != next).then_some(next)
    }
}

#[derive(Default)]
pub(super) struct Background {
    focus: Focus,
    view: Option<View>,
    games: Option<Matching>,
    serial: u32,
    watch: Option<u32>,
    next_test_press: Option<Instant>,
    reminder_pad: ReminderPad,
}

impl Background {
    pub fn parked(&self) -> bool {
        self.view.is_some()
    }

    pub fn auto_started(&self) -> bool {
        self.view.as_ref().is_some_and(|v| v.automatic)
    }

    // Players and Updates may be opened from the tray during play. Those
    // panels must not pause a game just because they restored the window.
    pub fn resume_here(&self, w: &App) -> bool {
        let page = w.get_page();
        page.is_empty() || self.view.as_ref().is_some_and(|v| v.page == page)
    }

    pub fn away(&self, w: &App) -> bool {
        self.focus.away && w.window().is_visible() && focus::editor_focus(w) != Some(true)
    }
}

impl Editor {
    fn watch_next_press(&mut self) {
        self.background.next_test_press = None;
        let ticket = self.background.serial.wrapping_add(1);
        self.background.serial = ticket;
        if self.send(Request::WatchUse(Some(ticket))).is_ok() {
            self.background.watch = Some(ticket);
        }
    }

    fn stop_watching(&mut self) {
        self.shell.popup.cancel_resume();
        self.background.games = None;
        self.background.next_test_press = None;
        if self.background.watch.take().is_some() {
            let _ = self.send(Request::WatchUse(None));
        }
    }

    // A taskbar restore, a tray command or an editor click has already
    // brought the editor back. Record the visit before waiting for Pause.
    // Focus can move to the game again before the relay acknowledges it.
    pub(super) fn editor_returning(&mut self) {
        self.background.focus.update(Instant::now(), Some(true));
        self.stop_watching();
    }

    fn can_leave_editor(&self, w: &App) -> bool {
        !self.book.recovery
            && !w.get_ask_resume()
            && !w.get_creating()
            && !w.get_cal_running()
            && !w.get_listening()
            && !w.get_capturing()
            && !w.get_input_busy()
    }

    fn can_resume_test(&self, w: &App) -> bool {
        w.get_testing() && w.get_page().is_empty() && w.get_can_play() && self.can_leave_editor(w)
    }

    fn can_auto_play(&self, w: &App) -> bool {
        w.get_play_on_switch()
            && !w.get_testing()
            && self.can_leave_editor(w)
            && matches!(w.get_page().as_str(), "" | "tools" | "input" | "alerts")
    }

    /// Keep the exact inspector mounted until Edit returns. Only a match
    /// from the foreground watcher should replace the current game's index.
    pub(super) fn play_preserving_view(
        &mut self,
        w: &App,
        saved_game: Option<usize>,
    ) -> Result<(), String> {
        let view = View {
            profile: self.book.current,
            layer: self.layer,
            page: w.get_page(),
            automatic: saved_game.is_some(),
        };
        if self.book.dirty() {
            self.book.park(
                &mut self.players,
                self.layer,
                super::workspace::DraftChoice::Keep,
            )?;
        }
        // Resolve against the saved library after parking the draft. A
        // reordered draft may have a completely different game at this index.
        if let Some(game) = saved_game {
            self.players.automatic = game;
        }
        self.layer = 0;
        self.background.view = Some(view);
        w.set_parked_edit(true);
        if let Err(e) = self.play_saved_revision(w) {
            self.restore_view(w, true);
            return Err(e);
        }
        Ok(())
    }

    /// Returning via the taskbar, the tray, the launcher or a controller
    /// restores the same draft, even after a different game took focus.
    pub(super) fn restore_view(&mut self, w: &App, restore: bool) -> bool {
        let Some(view) = self.background.view.take() else {
            return false;
        };
        w.set_parked_edit(false);
        if !restore {
            return false;
        }
        self.book.unpark(&mut self.players, None);
        self.book.current = view.profile;
        self.layer = view.layer;
        w.set_page(view.page);
        self.restart(w);
        true
    }

    pub(super) fn background_tick(&mut self, w: &App) {
        if self.shell.offline || self.client.is_none() {
            self.background.focus = Focus::default();
            self.stop_watching();
            return;
        }
        // A real minimize, a login session and an explicit Play already
        // have their own pause/resume path. No focus polling in those cases.
        if self.opening || self.shell.activating() {
            return;
        }
        if w.get_playing() && !self.background.parked() {
            self.background.focus = Focus::default();
            self.stop_watching();
            return;
        }
        if w.window().is_minimized() || !w.window().is_visible() {
            self.background.focus.seen = false;
            self.background.focus.lost = None;
            if !self.background.parked() {
                self.stop_watching();
            }
            return;
        }
        let now = Instant::now();
        let active = focus::editor_focus(w);
        let change = self.background.focus.update(now, active);
        match change {
            Some(Change::Leave) if !w.get_playing() => {
                if self.can_auto_play(w) {
                    self.background.games = Matching::foreground(&self.book.saved);
                }
                self.watch_next_press();
            }
            Some(Change::Return) => {
                self.stop_watching();
                // Wayland compositors need not expose minimized state.
                if w.get_playing()
                    && self.background.parked()
                    && self.background.resume_here(w)
                    && let Err(e) = self.command(w, "edit")
                {
                    w.set_hint(e.into());
                }
            }
            _ => {}
        }
        if active != Some(false) || !self.background.focus.away || w.get_playing() {
            return;
        }
        if self.background.next_test_press.is_some_and(|at| now < at)
            && self.can_resume_test(w)
            && let Some(pointer) = self.background.reminder_pad.update(&self.snapshot)
        {
            self.shell.popup.pointer(pointer);
        }
        if self.background.next_test_press.is_some() && self.shell.popup.resume_clicked() {
            self.stop_watching();
            if self.can_resume_test(w) {
                // The game is already in front. Never reactivate an older
                // game or implicitly save the controls under test.
                self.game_window = Default::default();
                let result = if self.book.dirty() {
                    self.resume_choice(w, "resume-saved")
                } else {
                    self.start_play(w)
                };
                if let Err(e) = result {
                    self.input_issue(w, e);
                }
            }
            return;
        }
        if let Some(game) = self.background.games.as_ref().and_then(Matching::latest)
            && game != 0
            && self.can_auto_play(w)
        {
            self.stop_watching();
            match self.play_preserving_view(w, Some(game)) {
                Ok(()) => self.watch_next_press(),
                Err(e) => self.input_issue(w, e),
            }
        } else if self.background.next_test_press.is_some_and(|at| now >= at) {
            self.shell.popup.cancel_resume();
            self.background.next_test_press = None;
            if w.get_testing() && w.get_page().is_empty() {
                // Take a fresh snapshot of held inputs. A timer by itself,
                // drift or a long hold must never generate another hint.
                self.watch_next_press();
            }
        }
    }

    // The relay pairs an unexpected pause with an error. Restore the
    // draft, leave the game focused, and keep a minimized editor reachable.
    pub(super) fn input_issue(&mut self, w: &App, message: String) {
        if self.background.away(w) {
            self.stop_watching();
            self.notify(
                "PadRelay · Input paused",
                "Open PadRelay to check setup",
                0,
                3500,
                false,
            );
        } else {
            focus::show(w);
        }
        w.set_hint(message.into());
    }

    pub(super) fn first_use(&mut self, w: &App, ticket: u32, status: InputStatus) {
        if self.background.watch != Some(ticket) {
            return;
        }
        self.background.watch = None;
        if focus::editor_focus(w) == Some(true) {
            return;
        }
        let (title, text) = match status {
            InputStatus::Playing if w.get_playing() => (
                "PadRelay · Playing",
                if self.book.dirty() {
                    "Saved controls active · Draft kept"
                } else {
                    "Saved controls active"
                },
            ),
            InputStatus::Playing => return,
            InputStatus::Paused if w.get_page() == "steam-tutorial" => (
                "PadRelay · Setup guide open",
                "Go back to Advanced input to play",
            ),
            InputStatus::Paused if w.get_page() == "input-advanced" => {
                ("PadRelay · Advanced input open", "Choose Play in PadRelay")
            }
            InputStatus::Paused if self.can_resume_test(w) => {
                self.background.reminder_pad = ReminderPad::default();
                let title = "Test mode · Right pad + R2";
                let text = if self.book.dirty() {
                    "Click to play saved controls"
                } else {
                    "Click to resume game input"
                };
                if !self.shell.popup.show_resume(title, text, RESUME_MS) {
                    self.notify(
                        "PadRelay · Test mode",
                        "Choose Play in PadRelay",
                        0,
                        RESUME_MS,
                        false,
                    );
                }
                self.background.next_test_press =
                    Some(Instant::now() + Duration::from_millis(RESUME_MS.into()));
                return;
            }
            InputStatus::Paused if self.book.recovery => {
                ("PadRelay · Input paused", "Review and save your controls")
            }
            InputStatus::Paused if w.get_page() == "cal" => {
                ("PadRelay · Input paused", "Close calibration to play")
            }
            InputStatus::Paused if !w.get_play_on_switch() => (
                "PadRelay · Input paused",
                "Choose Play or minimize PadRelay",
            ),
            InputStatus::Paused if w.get_ask_resume() || w.get_creating() => (
                "PadRelay · Input paused",
                "Finish the open step in PadRelay",
            ),
            InputStatus::Paused => ("PadRelay · Input paused", "Choose Play in PadRelay"),
            InputStatus::Starting => ("PadRelay · Connecting", "Preparing Xbox input"),
            InputStatus::Unavailable => ("PadRelay · Xbox unavailable", "Open Tools → Check setup"),
            InputStatus::DesktopBlocked => (
                "PadRelay · Desktop input blocked",
                "Open Tools → Check setup",
            ),
        };
        self.notify(title, text, 0, HINT_MS, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_requires_one_pad_from_touch_through_trigger_release() {
        let mut pad = ReminderPad::default();
        let mut state = Snapshot::default();
        state.ids[0] = Some(7);
        state.ids[1] = Some(9);
        let mut frame = padrelay::input::Frame::default();
        frame.pads[1] = Some((0.1, 0.5));
        state.frames[0] = Some(frame);
        assert!(matches!(
            pad.update(&state),
            Some(Pointer::Point { down: false, .. })
        ));
        frame.axes[5] = 29_000;
        state.frames[1] = Some(frame);
        assert_eq!(pad.update(&state), None);
        state.frames[0] = Some(frame);
        assert!(matches!(
            pad.update(&state),
            Some(Pointer::Point { down: true, .. })
        ));
        state.ids[0] = Some(8);
        assert_eq!(pad.update(&state), Some(Pointer::Hidden));
        frame.axes[5] = 0;
        state.frames[0] = Some(frame);
        assert!(matches!(
            pad.update(&state),
            Some(Pointer::Point { down: false, .. })
        ));
        frame.axes[5] = 30_000;
        state.frames[0] = Some(frame);
        pad.update(&state);
        frame.pads[1] = None;
        state.frames[0] = Some(frame);
        assert_eq!(pad.update(&state), Some(Pointer::Hidden));
        frame.axes[5] = 0;
        frame.pads[1] = Some((0.2, 0.4));
        state.frames[0] = Some(frame);
        pad.update(&state);
        frame.axes[5] = 30_000;
        state.frames[0] = Some(frame);
        pad.update(&state);
        frame.axes[5] = 0;
        state.frames[0] = Some(frame);
        assert_eq!(pad.update(&state), Some(Pointer::Click));
        assert_eq!(pad.update(&state), None);
    }

    #[test]
    fn only_a_settled_departure_from_a_focused_editor_can_start_play() {
        let now = Instant::now();
        let mut state = Focus::default();
        for i in [0, 1, 2] {
            assert_eq!(
                state.update(now + Duration::from_secs(i), Some(false)),
                None
            );
        }
        let now = now + Duration::from_secs(4);
        assert_eq!(state.update(now, Some(true)), None);
        assert_eq!(state.update(now, Some(false)), None);
        assert_eq!(state.update(now + SETTLE / 2, Some(true)), None);
        assert_eq!(state.update(now + SETTLE, Some(false)), None);
        assert_eq!(state.update(now + SETTLE * 2, None), None);
        assert_eq!(state.update(now + SETTLE * 3, Some(false)), None);
        assert_eq!(
            state.update(now + SETTLE * 4, Some(false)),
            Some(Change::Leave)
        );
        assert_eq!(state.update(now + SETTLE * 5, Some(false)), None);
        assert_eq!(
            state.update(now + SETTLE * 6, Some(true)),
            Some(Change::Return)
        );
        assert_eq!(state.update(now + SETTLE * 7, Some(true)), None);
    }
}

//! Scanning and foreground matching stay off both the UI and the controller loop.
use crate::{games, profiles::Library, relay::Choices};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};

fn profile_for(focus: games::Focus, profiles: &[usize], last: usize) -> usize {
    match focus {
        games::Focus::Game(i) => profiles[i],
        games::Focus::PadRelay => last,
        games::Focus::Other => 0,
    }
}

pub struct Matching {
    stop: Sender<()>,
    updates: Receiver<usize>,
}
impl Drop for Matching {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}
impl Matching {
    pub fn start(lib: &Library, initial: usize) -> Option<Self> {
        Self::spawn(lib, initial, false)
    }

    /// While Edit is in the background, only the exact foreground game
    /// can start play. Never retain a previous game over an owned window.
    pub fn foreground(lib: &Library) -> Option<Self> {
        Self::spawn(lib, 0, true)
    }

    fn spawn(lib: &Library, initial: usize, foreground_only: bool) -> Option<Self> {
        if lib.games.is_empty() {
            return None;
        }
        let (paths, indices) = lib.match_list();
        let (stop, halt) = mpsc::channel();
        let (tx, updates) = mpsc::channel();
        std::thread::spawn(move || {
            let mut matcher = games::Matcher::new(&paths);
            if foreground_only && !matcher.can_identify_foreground() {
                return;
            }
            let mut last = initial;
            loop {
                let n = if foreground_only {
                    profile_for(matcher.foreground(), &indices, 0)
                } else {
                    profile_for(matcher.poll(), &indices, last)
                };
                if n != last {
                    if tx.send(n).is_err() {
                        break;
                    }
                    last = n;
                }
                if halt.recv_timeout(matcher.interval()) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        Some(Self { stop, updates })
    }
    pub fn latest(&self) -> Option<usize> {
        self.updates.try_iter().last()
    }
}

#[derive(Default)]
pub struct Players {
    pub automatic: usize,
    pub pinned: [Option<usize>; 4],
    pub matcher: Option<Matching>,
}
impl Players {
    pub fn resolve(&self) -> Choices {
        self.pinned.map(|n| n.unwrap_or(self.automatic))
    }
    pub fn rebind(&mut self, old: &Library, current: &Library) {
        let remap = |n| current.corresponding(old, n);
        for pin in &mut self.pinned {
            *pin = pin.and_then(remap);
        }
        self.automatic = remap(self.automatic).unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_player_profiles_over_a_game_does_not_interrupt_automatic_slots() {
        let profiles = [1, 1, 2];
        assert_eq!(profile_for(games::Focus::Game(2), &profiles, 0), 2);
        assert_eq!(profile_for(games::Focus::PadRelay, &profiles, 2), 2);
        assert_eq!(profile_for(games::Focus::Game(1), &profiles, 2), 1);
        assert_eq!(profile_for(games::Focus::Other, &profiles, 2), 0);
    }
    #[test]
    fn pin_follows_executable_and_other_players_stay_automatic() {
        let temp = tempfile::tempdir().unwrap();
        let mut l = Library::default();
        for name in ["A", "B"] {
            l.add(name, temp.path().join(name), None).unwrap();
        }
        let mut players = Players {
            automatic: 2,
            pinned: [None, Some(1), Some(0), Some(2)],
            matcher: None,
        };
        assert_eq!(players.resolve(), [2, 1, 0, 2]);
        let mut shortened = l.clone();
        shortened.games.remove(0);
        players.rebind(&l, &shortened);
        assert_eq!(players.pinned, [None, None, Some(0), Some(1)]);
        assert_eq!(players.resolve(), [1, 1, 0, 1]);
        players.rebind(&shortened, &Library::default());
        assert_eq!(players.resolve(), [0; 4]);
    }
}

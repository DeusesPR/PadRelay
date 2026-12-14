//! Scanning and foreground matching stay off both the UI and the controller loop.
use padrelay::{
    games::{self, GameCandidate},
    profiles::Library,
    relay::Choices,
};
use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::Duration,
};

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
    pub fn start(lib: &Library) -> Option<Self> {
        if lib.games.is_empty() {
            return None;
        }
        let (paths, indices) = lib.match_list();
        let (stop, halt) = mpsc::channel();
        let (tx, updates) = mpsc::channel();
        std::thread::spawn(move || {
            let interval = Duration::from_millis(if cfg!(windows) { 180 } else { 1200 });
            let mut last = 0;
            loop {
                let n = games::running(&paths).map_or(0, |i| indices[i]);
                if n != last {
                    if tx.send(n).is_err() {
                        break;
                    }
                    last = n;
                }
                if halt.recv_timeout(interval) != Err(RecvTimeoutError::Timeout) {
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
        for profile in self.pinned.iter_mut().flatten() {
            if *profile > 0 {
                *profile = old
                    .games
                    .get(*profile - 1)
                    .and_then(|g| g.executables.iter().find_map(|p| current.find(p)))
                    .unwrap_or(usize::MAX);
            }
        }
        for p in &mut self.pinned {
            if *p == Some(usize::MAX) {
                *p = None;
            }
        }
        self.automatic = 0;
    }
}

#[derive(Default)]
pub struct Picker {
    pub pending: Option<Receiver<Vec<GameCandidate>>>,
    pub games: Vec<GameCandidate>,
    pub shown: Vec<usize>,
    pub scanned: bool,
}
impl Picker {
    pub fn scan(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(games::discover());
        });
        self.pending = Some(rx);
    }
    pub fn receive(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        self.games = match rx.try_recv() {
            Ok(data) => data,
            Err(mpsc::TryRecvError::Disconnected) => vec![],
            Err(_) => return false,
        };
        self.pending = None;
        self.scanned = true;
        true
    }
    pub fn filter(&mut self, query: &str) {
        let q = query.trim().to_lowercase();
        self.shown = self
            .games
            .iter()
            .enumerate()
            .filter_map(|(i, g)| {
                (q.is_empty()
                    || g.title.to_lowercase().contains(&q)
                    || g.store.to_lowercase().contains(&q))
                .then_some(i)
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    }
}

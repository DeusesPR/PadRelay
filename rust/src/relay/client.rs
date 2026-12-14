//! Drain the helper's output even while a native file dialog owns the UI.
//! Coalesce idle frames, retain ordered input edges and bound the backlog.
use crate::relay::{Edge, Notice, Request, Snapshot};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Inbox {
    pub latest: Option<Snapshot>,
    pub edges: VecDeque<Edge>,
    pub events: VecDeque<Notice>,
    pub stopped: bool,
}

impl Inbox {
    fn push(&mut self, n: Notice) {
        match n {
            Notice::Input(s, edges) => {
                if self.latest.is_some_and(|prior| prior.ids != s.ids) {
                    self.edges.retain(|e| s.ids[e.slot] == Some(e.id));
                }
                self.latest = Some(*s);
                self.edges.extend(
                    edges
                        .into_iter()
                        .filter(|e| e.slot < 4 && s.ids[e.slot] == Some(e.id)),
                );
                while self.edges.len() > 1024 {
                    self.edges.pop_front();
                }
            }
            other => {
                match &other {
                    Notice::Started => self.edges.clear(),
                    Notice::Editing { state, .. } => {
                        // The opening press may still be held. Seed its exact
                        // report before accepting any later editor edges.
                        self.latest = Some(**state);
                        self.edges.clear();
                    }
                    _ => {}
                }
                if self.events.len() >= 64 {
                    self.events.pop_front();
                }
                self.events.push_back(other);
            }
        }
    }
}

pub struct Client {
    child: Child,
    inbox: Arc<Mutex<Inbox>>,
}
impl Client {
    pub fn new(source: crate::input::Source) -> Result<Self, String> {
        Self::launch(source, None, super::SLOTS)
    }
    pub(crate) fn launch(
        source: crate::input::Source,
        temporary_config: Option<&std::path::Path>,
        limit: usize,
    ) -> Result<Self, String> {
        let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        command.arg("--relay");
        source.configure(&mut command);
        if let Some(parent) = temporary_config {
            command.env(
                if cfg!(windows) {
                    "APPDATA"
                } else {
                    "XDG_CONFIG_HOME"
                },
                parent,
            );
        }
        if limit != super::SLOTS {
            command.arg("--max-players").arg(limit.to_string());
        }
        // The owner handles console interrupts. Dropping its pipe gives the
        // service time to release held outputs before shutdown.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start the controller service. {e}"))?;
        let mut reader = BufReader::new(child.stdout.take().ok_or("Missing controller pipe.")?);
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let queue = inbox.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::with_capacity(2048);
            loop {
                bytes.clear();
                if !matches!(
                    reader.by_ref().take(65536).read_until(b'\n', &mut bytes),
                    Ok(1..=65535)
                ) {
                    break;
                }
                let Ok(n) = serde_json::from_slice(&bytes) else {
                    break;
                };
                queue.lock().unwrap().push(n);
            }
            queue.lock().unwrap().stopped = true;
        });
        Ok(Self { child, inbox })
    }
    pub fn read(&self) -> Inbox {
        std::mem::take(&mut *self.inbox.lock().unwrap())
    }
    pub fn send(&mut self, command: Request) -> Result<(), String> {
        let mut data = serde_json::to_vec(&command).map_err(|e| e.to_string())?;
        data.push(b'\n');
        self.child
            .stdin
            .as_mut()
            .ok_or("Controller service closed.")?
            .write_all(&data)
            .map_err(|_| "Controller service closed.".into())
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let start = Instant::now();
        while matches!(self.child.try_wait(), Ok(None)) {
            if start.elapsed() >= Duration::from_secs(5) {
                let _ = self.child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalescing_keeps_press_release_order_and_drops_stale_ids() {
        let mut queue = Inbox::default();
        let mut s = Snapshot::default();
        s.ids[1] = Some(12);
        for b in [1, 0] {
            let mut e = Edge {
                slot: 1,
                id: 12,
                frame: Default::default(),
                time_ms: 0,
            };
            e.frame.buttons = b;
            queue.push(Notice::Input(Box::new(s), vec![e]));
        }
        assert_eq!(
            queue
                .edges
                .iter()
                .map(|e| e.frame.buttons)
                .collect::<Vec<_>>(),
            [1, 0]
        );
        s.ids[1] = Some(22);
        queue.push(Notice::Input(Box::new(s), vec![]));
        assert!(queue.edges.is_empty());
    }
}

#[cfg(test)]
mod transitions {
    use super::*;
    use crate::input::Frame;
    #[test]
    fn an_opening_press_cannot_be_mistaken_for_a_return_press() {
        let mut queue = Inbox::default();
        let mut opening = Snapshot::default();
        let edge = |buttons| Edge {
            slot: 1,
            id: 7,
            frame: Frame {
                buttons,
                ..Default::default()
            },
            time_ms: 0,
        };
        opening.frames[1] = Some(edge(1 << 10).frame);
        opening.ids[1] = Some(7);
        queue.push(Notice::Input(Box::new(opening), vec![edge(1 << 10)]));
        queue.push(Notice::Started);
        queue.push(Notice::Editing {
            player: Some(1),
            profile: 0,
            layers: [0; 4],
            state: Box::new(opening),
        });
        assert_eq!(queue.latest, Some(opening));
        assert!(queue.edges.is_empty());
        let mut released = opening;
        released.frames[1] = Some(Frame::default());
        queue.push(Notice::Input(
            Box::new(released),
            vec![edge(0), edge(1 << 10), edge(0)],
        ));
        assert_eq!(
            queue
                .edges
                .iter()
                .map(|e| e.frame.buttons)
                .collect::<Vec<_>>(),
            vec![0, 1 << 10, 0]
        );
    }
}

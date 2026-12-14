//! This runs only in the diskless guest after its kernel and inode checks.
use super::{DESKTOP, LIMIT, PAD, Reader, SCRIPT, devices, root, until};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
};

struct Terminal {
    process: Child,
    events: Receiver<String>,
}

impl Terminal {
    fn start(args: &[&str]) -> Self {
        fs::write("/run/cli.script", SCRIPT).unwrap();
        advance(0);
        let mut process = Command::new("/relay/padrelay")
            .args(args)
            .uid(1000)
            .gid(1000)
            .env("PADRELAY_SDL_SCRIPT", "/run/cli.script")
            .env("PADRELAY_SDL_CURSOR", "/run/cli.cursor")
            .env("PADRELAY_SDL_RUMBLE", "/run/cli.rumble")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = process.stdout.take().unwrap();
        let (tx, events) = channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Self { process, events }
    }

    fn wait(&self, needle: &str) -> String {
        let deadline = std::time::Instant::now() + LIMIT;
        loop {
            let result = self
                .events
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap_or_else(|e| panic!("Waiting for {needle}: {e}"));
            assert!(!result.contains("/run/"));
            if result.contains(needle) {
                return result;
            }
        }
    }

    fn send(&mut self, text: &str) {
        writeln!(self.process.stdin.as_mut().unwrap(), "{text}").unwrap();
    }

    fn signal(&self, signal: i32) {
        // SAFETY: the process belongs to this test, and is still unreaped.
        assert_eq!(unsafe { libc::kill(self.process.id() as i32, signal) }, 0);
    }

    fn finished(&mut self) {
        assert!(until("terminal shutdown", || self.process.try_wait().unwrap()).success());
        assert!(devices(PAD, 0).is_empty());
        assert!(devices(DESKTOP, 0).is_empty());
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn advance(n: u8) {
    fs::write("/run/cli.next", n.to_string()).unwrap();
    fs::rename("/run/cli.next", "/run/cli.cursor").unwrap();
}

pub(super) fn verify() {
    let saved = root().unwrap().join("preferences.json");
    let before = fs::read(&saved).unwrap();
    let external = "/run/player.conf";
    fs::write(external, "[buttons]\na=b\nl4=y\n").unwrap();

    // A monitored preview sees real scripted edges. No preview command, even
    // a desktop action, may create an output or modify the saved controls.
    let mut preview = Terminal::start(&["preview", "--profile", external]);
    preview.wait("\"players\":4");
    advance(1);
    preview.wait("\"Xbox B\"");
    preview.wait("18000");
    preview.send("player 2");
    preview.wait("\"player\":2");
    preview.send("up a");
    preview.send("down l4");
    preview.wait("Xbox Y");
    assert!(devices(PAD, 0).is_empty());
    assert!(devices(DESKTOP, 0).is_empty());
    preview.send("quit");
    preview.finished();

    let mut live = Terminal::start(&[
        "run",
        "--max-players",
        "1",
        "--stdio",
        "--profile",
        external,
    ]);
    live.wait("\"started\"");
    let mut reader = Reader::new(&devices(PAD, 1)[0]);
    advance(1);
    reader.event(1, 0x131, 1);
    reader.event(1, 0x131, 0);
    fs::write(external, "[buttons]\nl4=invalid\n").unwrap();
    live.send("reload");
    live.wait("\"rejected\"");
    advance(2);
    reader.event(1, 0x134, 1);
    advance(3);
    reader.event(1, 0x134, 0);
    fs::write(external, "[buttons]\nl4=x\n").unwrap();
    live.signal(libc::SIGHUP);
    live.wait("\"reloaded\"");
    advance(4);
    reader.event(1, 0x133, 1);
    assert_eq!(devices(PAD, 1).len(), 1);
    // An external file introducing desktop bindings must not enable them
    // silently while the user is playing.
    fs::write(external, "[buttons]\nl4=key-65\n").unwrap();
    live.wait("\"rejected\"");
    reader.confirm_held(0x133);
    assert!(devices(DESKTOP, 0).is_empty());
    live.signal(libc::SIGINT);
    live.finished();

    // A named game uses the private profile and never writes a default.
    let mut game = Terminal::start(&[
        "run",
        "--stdio",
        "--game",
        "Second player",
        "--max-players",
        "2",
    ]);
    game.wait("\"started\"");
    let mut reader = Reader::new(&devices(PAD, 2)[0]);
    advance(1);
    reader.event(1, 0x131, 1);
    reader.event(1, 0x131, 0);
    game.send("quit");
    game.finished();
    assert_eq!(fs::read(saved).unwrap(), before);
    println!("Terminal preview, player cap, live reload, saved game, Ctrl+C and shutdown passed");
}

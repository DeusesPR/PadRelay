//! Use the active X11 window as a hint, never as proof of game identity.
//! The matcher still checks the process owner and executable in /proc.
use x11rb::{
    connection::Connection,
    protocol::xproto::{Atom, AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, Window},
    rust_connection::RustConnection,
};

pub(super) struct Display {
    connection: RustConnection,
    root: Window,
    active_window: Atom,
    window_pid: Atom,
}

fn local_display(name: &str) -> Option<String> {
    // Force the Unix socket transport, even if the socket is missing.
    let name = name.strip_prefix("unix/").unwrap_or(name);
    let suffix = name
        .strip_prefix("unix:")
        .or_else(|| name.strip_prefix(':'))?;
    let (n, screen) = suffix.split_once('.').unwrap_or((suffix, "0"));
    Some(format!(
        "unix/:{}.{}",
        n.parse::<u16>().ok()?,
        screen.parse::<u16>().ok()?
    ))
}

// XWayland does not see the whole desktop. Use only a local X11 session
// for foreground game selection and optional keyboard/mouse shortcuts.
pub(crate) fn session_name() -> Option<String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var_os("WAYLAND_SOCKET").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.eq_ignore_ascii_case("wayland"))
    {
        return None;
    }
    local_display(&std::env::var("DISPLAY").ok()?)
}

impl Display {
    pub fn open() -> Option<Self> {
        let name = session_name()?;
        let (connection, screen) = RustConnection::connect(Some(&name)).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let atom = |name| Some(connection.intern_atom(false, name).ok()?.reply().ok()?.atom);
        let active_window = atom(b"_NET_ACTIVE_WINDOW")?;
        let window_pid = atom(b"_NET_WM_PID")?;
        Some(Self {
            connection,
            root,
            active_window,
            window_pid,
        })
    }

    fn value(&self, window: Window, atom: Atom, kind: AtomEnum) -> Option<u32> {
        let property = self
            .connection
            .get_property(false, window, atom, kind, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        if property.type_ != u32::from(kind) || property.bytes_after != 0 {
            return None;
        }
        property.value32()?.next().filter(|v| *v != 0)
    }

    fn active(&self) -> Option<Window> {
        self.value(self.root, self.active_window, AtomEnum::WINDOW)
    }

    pub fn pid(&self) -> Option<u32> {
        let w = self.active()?;
        self.value(w, self.window_pid, AtomEnum::CARDINAL)
    }
}

/// Remember only the client active at the controller's request. A full-screen
/// game may iconify on focus loss, leaving no window for the WM to fall back to.
pub struct ReturnTarget {
    window: Window,
    pid: u32,
}

impl ReturnTarget {
    fn owner(d: &Display, window: Window) -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        let pid = d.value(window, d.window_pid, AtomEnum::CARDINAL)?;
        if pid == std::process::id() {
            return None;
        }
        let info = std::fs::metadata(format!("/proc/{pid}")).ok()?;
        (info.uid() == unsafe { libc::geteuid() }).then_some(pid)
    }

    fn active(d: &Display) -> Option<Self> {
        let window = d.active()?;
        Some(Self {
            window,
            pid: Self::owner(d, window)?,
        })
    }

    pub fn remember() -> Option<Self> {
        Self::active(&Display::open()?)
    }

    pub fn resume(self) {
        if let Some(d) = Display::open() {
            self.request(&d);
        }
    }

    fn request(&self, d: &Display) -> Option<()> {
        // An XID can be re-used while the player is editing. Never activate a
        // replacement, or claim pager privileges to bypass focus prevention.
        if Self::owner(d, self.window)? != self.pid {
            return None;
        }
        let from = d
            .active()
            .filter(|&w| d.value(w, d.window_pid, AtomEnum::CARDINAL) == Some(std::process::id()))
            .unwrap_or_default();
        let message = ClientMessageEvent::new(32, self.window, d.active_window, [1, 0, from, 0, 0]);
        d.connection
            .send_event(
                false,
                d.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                message,
            )
            .ok()?
            .check()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::local_display;
    #[test]
    fn connect_only_to_local_display_numbers() {
        for name in [":0", "unix:0", "unix/:0.0"] {
            assert_eq!(local_display(name).as_deref(), Some("unix/:0.0"));
        }
        assert_eq!(local_display(":39020.1").as_deref(), Some("unix/:39020.1"));
        for name in [
            "",
            "host:1",
            "tcp/localhost:1",
            ":3.4.5",
            "unix:/file",
            ":70000",
        ] {
            assert_eq!(local_display(name), None);
        }
    }
}

#[cfg(test)]
mod focused_game {
    use super::*;
    use crate::games::{Focus, match_proc::ProcIndex};
    use std::{
        path::Path,
        process::{Child, Command},
    };
    use x11rb::{
        protocol::xproto::{CreateWindowAux, PropMode, WindowClass},
        wrapper::ConnectionExt as _,
    };

    struct Player(Child);
    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[test]
    #[ignore = "requires a private X11 server (xvfb-run)"]
    fn x11_tracks_the_focused_game_and_honors_property_types() {
        let mut server = Display::open().expect("use Xvfb without a Wayland display");
        let c = &server.connection;
        // Only write to our own unmapped windows, never to the real root.
        let create = || {
            let w = c.generate_id().unwrap();
            c.create_window(
                0,
                w,
                server.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::default(),
            )
            .unwrap()
            .check()
            .unwrap();
            w
        };
        let root = create();
        let windows = [create(), create(), create()];
        server.root = root;
        let dir = tempfile::tempdir().unwrap();
        let paths = ["first", "second"].map(|s| dir.path().join(s));
        let children = paths.each_ref().map(|p| {
            std::fs::copy("/bin/sleep", p).unwrap();
            Player(Command::new(p).arg("30").spawn().unwrap())
        });
        let owner = std::process::id();
        for (window, pid) in
            windows
                .into_iter()
                .zip([children[0].0.id(), children[1].0.id(), owner])
        {
            c.change_property32(
                PropMode::REPLACE,
                window,
                server.window_pid,
                AtomEnum::CARDINAL,
                &[pid],
            )
            .unwrap()
            .check()
            .unwrap();
        }
        let index = ProcIndex::build(&paths);
        let focus = |w| {
            c.change_property32(
                PropMode::REPLACE,
                root,
                server.active_window,
                AtomEnum::WINDOW,
                &[w],
            )
            .unwrap()
            .check()
            .unwrap();
            index.search(
                Path::new("/proc"),
                owner,
                unsafe { libc::geteuid() },
                server.pid(),
            )
        };
        assert_eq!(focus(windows[1]), Focus::Game(1));
        let game = ReturnTarget::active(&server).expect("active game");
        assert_eq!(focus(windows[2]), Focus::PadRelay);
        assert!(ReturnTarget::active(&server).is_none());
        // Our private mock root also plays the role of the WM.
        use x11rb::protocol::{Event, xproto::ChangeWindowAttributesAux};
        c.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
        )
        .unwrap()
        .check()
        .unwrap();
        assert_eq!(game.request(&server), Some(()));
        let Some(Event::ClientMessage(event)) = c.poll_for_event().unwrap() else {
            panic!("missing restore request");
        };
        assert_eq!(event.window, windows[1]);
        assert_eq!(event.type_, server.active_window);
        assert_eq!(event.data.as_data32(), [1, 0, windows[2], 0, 0]);

        // Recycle the target window for another valid user-owned process.
        c.change_property32(
            PropMode::REPLACE,
            windows[1],
            server.window_pid,
            AtomEnum::CARDINAL,
            &[children[0].0.id()],
        )
        .unwrap()
        .check()
        .unwrap();
        assert_eq!(game.request(&server), None);
        assert_eq!(focus(windows[0]), Focus::Game(0));
        // Ignore a bogus type and multi-value hints rather than trusting
        // the first number in a malformed window property.
        c.change_property32(
            PropMode::REPLACE,
            windows[0],
            server.window_pid,
            AtomEnum::WINDOW,
            &[owner],
        )
        .unwrap()
        .check()
        .unwrap();
        assert_eq!(server.pid(), None);
        c.change_property32(
            PropMode::REPLACE,
            windows[0],
            server.window_pid,
            AtomEnum::CARDINAL,
            &[owner, owner],
        )
        .unwrap()
        .check()
        .unwrap();
        assert_eq!(server.pid(), None);
    }
}

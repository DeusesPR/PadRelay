//! Use the active X11 window as a hint, never as proof of game identity.
//! The matcher still checks the process owner and executable in /proc.
use x11rb::{
    connection::Connection,
    protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window},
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

impl Display {
    pub fn open() -> Option<Self> {
        // XWayland's last active X11 window can be a *background* game.
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var_os("WAYLAND_SOCKET").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.eq_ignore_ascii_case("wayland"))
        {
            return None;
        }
        let name = local_display(&std::env::var("DISPLAY").ok()?)?;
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

    pub fn pid(&self) -> Option<u32> {
        let w = self.value(self.root, self.active_window, AtomEnum::WINDOW)?;
        self.value(w, self.window_pid, AtomEnum::CARDINAL)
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
        assert_eq!(focus(windows[2]), Focus::PadRelay);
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

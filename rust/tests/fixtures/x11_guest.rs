//! A game window and a real desktop session inside the diskless QA kernel.
//! Only the controller is scripted. No window or input device on the host
//! is reachable from this guest.
use super::{PAD, Reader, devices};
use padrelay::{
    actions,
    engine::Binding,
    layout::INPUTS,
    profiles::{DisplayOptions, Library, Store, root},
};
use std::{
    fs,
    path::Path,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::xproto::{
        Atom, AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, PropMode,
        Window, WindowClass,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

struct Editor(Child);
impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait<T>(description: &str, mut predicate: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(25);
    loop {
        if let Some(t) = predicate() {
            return t;
        }
        assert!(Instant::now() < end, "Timed out waiting for {description}");
        thread::sleep(Duration::from_millis(40));
    }
}

struct Game {
    server: RustConnection,
    desktop: Window,
    id: Window,
    active: Atom,
    pid: Atom,
}

impl Game {
    fn start() -> Self {
        let (server, screen) = x11rb::connect(None).unwrap();
        let desktop = server.setup().roots[screen].root;
        let atom = |name: &[u8]| {
            server
                .intern_atom(false, name)
                .unwrap()
                .reply()
                .unwrap()
                .atom
        };
        let pid = atom(b"_NET_WM_PID");
        let active = atom(b"_NET_ACTIVE_WINDOW");
        let manager = atom(b"_NET_SUPPORTING_WM_CHECK");
        wait("Openbox", || {
            server
                .get_property(false, desktop, manager, AtomEnum::WINDOW, 0, 1)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .next()
        });
        // The WM claims its check window before it starts managing clients.
        // Wait until it has selected the root's map requests as well.
        let current_desktop = atom(b"_NET_CURRENT_DESKTOP");
        wait("desktop initialization", || {
            let attrs = server.get_window_attributes(desktop).ok()?.reply().ok()?;
            if !attrs
                .all_event_masks
                .contains(EventMask::SUBSTRUCTURE_REDIRECT)
            {
                return None;
            }
            server
                .get_property(false, desktop, current_desktop, AtomEnum::CARDINAL, 0, 1)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .next()
        });
        let id = server.generate_id().unwrap();
        server
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                desktop,
                25,
                25,
                800,
                600,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new().background_pixel(0x204365),
            )
            .unwrap()
            .check()
            .unwrap();
        server
            .change_property8(
                PropMode::REPLACE,
                id,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                b"Practice game",
            )
            .unwrap();
        server
            .change_property8(
                PropMode::REPLACE,
                id,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                b"practice\0Practice\0",
            )
            .unwrap();
        server
            .change_property32(
                PropMode::REPLACE,
                id,
                pid,
                AtomEnum::CARDINAL,
                &[std::process::id()],
            )
            .unwrap();
        server.map_window(id).unwrap().check().unwrap();
        let game = Self {
            server,
            desktop,
            id,
            active,
            pid,
        };
        wait("the game to be visible", || {
            use x11rb::protocol::xproto::MapState;
            (game
                .server
                .get_window_attributes(id)
                .ok()?
                .reply()
                .ok()?
                .map_state
                == MapState::VIEWABLE)
                .then_some(())
        });
        println!("Game mapped on X11. Requesting initial focus.");
        game.activate(id);
        game.expect_game();
        game
    }

    fn activate(&self, id: Window) {
        // A task switcher asks the window manager to activate the target,
        // leaving the previous window open and letting the app minimize it.
        let activate = ClientMessageEvent::new(32, id, self.active, [2, 0, 0, 0, 0]);
        self.server
            .send_event(
                false,
                self.desktop,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                activate,
            )
            .unwrap()
            .check()
            .unwrap();
    }

    fn property(&self, id: Window, property: Atom, kind: Atom) -> Option<u32> {
        self.server
            .get_property(false, id, property, kind, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
    }

    fn foreground(&self) -> Option<Window> {
        self.property(self.desktop, self.active, AtomEnum::WINDOW.into())
    }

    fn expect_game(&self) {
        wait("the game to regain focus", || {
            (self.foreground()? == self.id).then_some(())
        });
    }

    fn expect_editor(&self, app: &Editor) -> Window {
        wait("the editor to receive focus", || {
            let window = self.foreground()?;
            (self.property(window, self.pid, AtomEnum::CARDINAL.into())? == app.0.id())
                .then_some(window)
        })
    }

    fn atom(&self, name: &[u8]) -> Atom {
        self.server
            .intern_atom(false, name)
            .unwrap()
            .reply()
            .unwrap()
            .atom
    }

    fn expect_maximized(&self, window: Window) {
        let property = self.atom(b"_NET_WM_STATE");
        let vertical = self.atom(b"_NET_WM_STATE_MAXIMIZED_VERT");
        let horizontal = self.atom(b"_NET_WM_STATE_MAXIMIZED_HORZ");
        wait("the restored editor to open maximized", || {
            let reply = self
                .server
                .get_property(false, window, property, AtomEnum::ATOM, 0, 64)
                .ok()?
                .reply()
                .ok()?;
            let state: Vec<_> = reply.value32()?.collect();
            (state.contains(&vertical) && state.contains(&horizontal)).then_some(())
        });
    }

    fn minimize(&self, window: Window) {
        let message =
            ClientMessageEvent::new(32, window, self.atom(b"WM_CHANGE_STATE"), [3, 0, 0, 0, 0]);
        self.server
            .send_event(
                false,
                self.desktop,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                message,
            )
            .unwrap()
            .check()
            .unwrap();
        self.expect_minimized(window);
    }

    fn expect_minimized(&self, window: Window) {
        let state = self.atom(b"WM_STATE");
        wait("window to minimize", || {
            (self.property(window, state, state)? == 3).then_some(())
        });
    }
}

fn controls() {
    let mut library = Library::default();
    let game = library
        .add("Practice", "/bin/verify".into(), Some(0))
        .unwrap();
    let layout = &mut library.profile_mut(game).unwrap().layout;
    for index in [1, 4] {
        let mut axis = layout.axis(0, index);
        axis.target = padrelay::axis::Target::DPad;
        layout.set_axis(0, index, axis).unwrap();
    }
    for (source, output) in [
        ("guide", "open-editor"),
        ("a", "b"),
        ("rs-right", "y"),
        ("lpad-left", "x"),
    ] {
        let i = INPUTS.iter().position(|s| *s == source).unwrap();
        layout.set_digital(
            0,
            i,
            Binding {
                output: actions::index(output).unwrap(),
                ..Default::default()
            },
        );
    }
    let mut store = Store::open(&root().unwrap()).unwrap();
    store.save(&library).unwrap();
    store
        .save_display_options(&DisplayOptions {
            open_maximized: true,
            ..Default::default()
        })
        .unwrap();
}

fn script() {
    let mut s = String::from("poll 1000000000\nadd 11 0x28de 0x1302\nend\n");
    // The game repeatedly presses A, opens the editor with Steam, then
    // returns to play with Steam. Leave each event visible until observed.
    for (i, button) in [0, 5, 5, 0, 5, 5, 0].into_iter().enumerate() {
        for n in [0, 1] {
            let t = (11_u64 + 2 * i as u64 + n) * 100_000_000;
            s.push_str(&format!(
                "poll {t}\nbutton 11 {button} {} {t}\nend\n",
                1 - n
            ));
        }
    }
    // A stick flick and a trackpad swipe both end before the getters run.
    s.push_str(
        "poll 2500000000
axis 11 2 32767 2470000000
axis 11 2 0 2480000000
touch 11 0 0 1 0.5 0.5 2490000000
touch 11 0 0 1 0 0.5 2495000000
touch 11 0 0 0 0 0.5 2500000000
end\n",
    );
    // First use the title bar, then switch apps without touching the editor.
    // Keep A held across the last round trip to catch stuck or replayed keys.
    for (i, button) in [5, 0, 5, 0, 0].into_iter().enumerate() {
        for n in [0, 1] {
            let t = (26_u64 + 2 * i as u64 + n) * 100_000_000;
            s.push_str(&format!(
                "poll {t}\nbutton 11 {button} {} {t}\nend\n",
                1 - n
            ));
        }
    }
    fs::write("fake.script", s).unwrap();
    fs::write("fake.cursor", "0").unwrap();
}

fn step(n: usize) {
    fs::write("next", n.to_string()).unwrap();
    fs::rename("next", "fake.cursor").unwrap();
    thread::sleep(Duration::from_millis(250));
}

fn game_action(pad: &mut Reader, n: usize) {
    step(n);
    pad.event(1, 0x131, 1); // Xbox B from the game profile
    step(n + 1);
    pad.event(1, 0x131, 0);
}

#[test]
#[ignore = "exclusively for the QEMU desktop with Openbox"]
fn controller_round_trip() {
    if !fs::read_to_string("/proc/cmdline")
        .is_ok_and(|cmd| cmd.split_whitespace().any(|s| s == "padrelay_qa_guest=1"))
        || !Path::new("/desktop-x11").exists()
    {
        return;
    }
    assert_eq!(
        fs::canonicalize("/proc/self/exe").unwrap(),
        Path::new("/bin/verify")
    );
    assert_eq!(root().unwrap(), Path::new("/run/PadRelay-Next"));
    assert_eq!(std::env::current_dir().unwrap(), Path::new("/run"));
    assert_eq!(unsafe { libc::geteuid() }, 1000);
    let game = Game::start();
    controls();
    script();
    let editor = Editor(
        Command::new("/relay/padrelay")
            .arg("--play")
            .env("PADRELAY_SDL_SCRIPT", "/run/fake.script")
            .env("PADRELAY_SDL_CURSOR", "/run/fake.cursor")
            .spawn()
            .unwrap(),
    );
    println!("Game active. Waiting for the unprivileged virtual controller.");
    let path = wait("the Xbox device", || {
        let input = fs::read_dir("/sys/class/input").ok()?;
        input
            .flatten()
            .find(|e| {
                let p = e.file_name();
                p.to_string_lossy().starts_with("event")
                    && fs::read_to_string(e.path().join("device/name"))
                        .is_ok_and(|s| s.trim() == PAD)
                    && fs::File::open(Path::new("/dev/input").join(p)).is_ok()
            })
            .map(|e| Path::new("/dev/input").join(e.file_name()))
    });
    let mut pad = Reader::new(&path);
    game.expect_game();
    thread::sleep(Duration::from_secs(1));
    game_action(&mut pad, 1);
    println!("X11 game profile mapped A to B.");
    for n in [3, 9] {
        step(n);
        let editor_id = game.expect_editor(&editor);
        game.expect_maximized(editor_id);
        step(n + 1);
        if n == 9 {
            // Some exclusive-fullscreen games minimize themselves as soon
            // as they lose focus. That leaves no ordinary MRU fallback.
            game.minimize(game.id);
        }
        assert_eq!(game.foreground(), Some(editor_id));
        println!("Steam opened the maximized editor. Returning with the same button.");
        step(n + 2);
        step(n + 3);
        game.expect_game();
        assert_eq!(devices(PAD, 1), std::slice::from_ref(&path));
        thread::sleep(Duration::from_secs(1));
        game_action(&mut pad, n + 4);
        println!("The game is focused again and A still produces Xbox B.");
    }
    step(15);
    for code in [0x134, 0x133] {
        pad.event(1, code, 1);
        pad.event(1, code, 0);
    }
    println!("Short stick and trackpad gestures produced Xbox Y and X.");
    step(16);
    let editor_id = game.expect_editor(&editor);
    step(17);
    game.expect_maximized(editor_id);
    println!("Minimizing the editor with the window manager.");
    game.minimize(editor_id);
    game.expect_game();
    thread::sleep(Duration::from_secs(1));
    game_action(&mut pad, 18);
    assert_eq!(devices(PAD, 1), std::slice::from_ref(&path));
    println!("Window-manager minimize resumed the saved game controls.");

    step(20);
    let editor_id = game.expect_editor(&editor);
    step(21);
    game.expect_maximized(editor_id);
    println!("Switching from Edit to the game without using Minimize.");
    game.activate(game.id);
    game.expect_game();
    game.expect_minimized(editor_id);
    step(22);
    pad.event(1, 0x131, 1);
    pad.confirm_held(0x131);
    assert_eq!(game.foreground(), Some(game.id));
    println!("Returning to the editor while holding A.");
    game.activate(editor_id);
    assert_eq!(game.expect_editor(&editor), editor_id);
    pad.event(1, 0x131, 0);
    game.expect_maximized(editor_id);
    println!("Switching straight back to the game with A still held.");
    game.activate(game.id);
    game.expect_game();
    game.expect_minimized(editor_id);
    assert!(!pad.held(0x131), "Resuming replayed the previous hold");
    step(23);
    game_action(&mut pad, 24);
    assert_eq!(game.foreground(), Some(game.id));
    assert_eq!(devices(PAD, 1), std::slice::from_ref(&path));
    println!(
        "Switching apps resumed play, released held input on return and kept the Xbox device."
    );
    drop(editor);
    assert!(devices(PAD, 0).is_empty());
    println!("PadRelay X11 controller and focus checks passed.");
}

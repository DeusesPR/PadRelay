//! The panel is a different service from desktop notifications. Exercise
//! sign-in and panel restarts on a private D-Bus, never the player's desktop.
#![cfg(all(target_os = "linux", feature = "editor"))]

use padrelay::tray::{Command, Tray};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use zbus::blocking::{Connection, connection::Builder};
use zbus::zvariant::OwnedValue;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const HOST: &str = "/StatusNotifierWatcher";
const NOTIFIER: &str = "org.freedesktop.Notifications";
const TIMEOUT: Duration = Duration::from_secs(4);

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const OBJECT: &str = "/org/freedesktop/portal/desktop";
const GROUP: &str = "org.freedesktop.appearance";
const INTERFACE: &str = "org.gnome.desktop.interface";
struct Settings;
#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl Settings {
    fn read_one(&self, group: &str, key: &str) -> OwnedValue {
        match (group, key) {
            (GROUP, "contrast") => OwnedValue::from(1u32),
            (INTERFACE, "enable-animations") => OwnedValue::from(false),
            _ => panic!("unexpected setting"),
        }
    }
}

struct Panel {
    visible: Arc<AtomicBool>,
    registrations: mpsc::Sender<String>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Panel {
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }

    fn register_status_notifier_item(&self, name: &str) {
        let _ = self.registrations.send(name.to_owned());
    }
}

struct Notifications(mpsc::Sender<(String, String)>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: &str,
        _replace: u32,
        _icon: &str,
        title: &str,
        body: &str,
        _actions: Vec<String>,
        _hints: HashMap<String, OwnedValue>,
        _timeout: i32,
    ) -> u32 {
        let _ = self.0.send((title.to_owned(), body.to_owned()));
        1
    }
}

fn panel(visible: &Arc<AtomicBool>, registrations: &mpsc::Sender<String>) -> Connection {
    Builder::session()
        .unwrap()
        .name(WATCHER)
        .unwrap()
        .serve_at(
            HOST,
            Panel {
                visible: Arc::clone(visible),
                registrations: registrations.clone(),
            },
        )
        .unwrap()
        .build()
        .unwrap()
}

fn eventually(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < TIMEOUT,
            "The tray did not follow the panel"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn session() {
    let (tx, notices) = mpsc::channel();
    let client = Builder::session()
        .unwrap()
        .method_timeout(TIMEOUT)
        .name(NOTIFIER)
        .unwrap()
        .name(PORTAL)
        .unwrap()
        .serve_at(OBJECT, Settings)
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", Notifications(tx))
        .unwrap()
        .build()
        .unwrap();
    let mut tray = Tray::start().unwrap();
    assert!(!tray.is_active());
    eventually(|| tray.take_contrast() == Some(true));
    eventually(|| tray.take_reduced_motion() == Some(true));
    assert_eq!(tray.take_reduced_motion(), None);
    client
        .emit_signal(
            None::<&str>,
            OBJECT,
            SETTINGS,
            "SettingChanged",
            &(INTERFACE, "enable-animations", OwnedValue::from(true)),
        )
        .unwrap();
    assert_eq!(tray.take_contrast(), None);
    for (key, value) in [("color-scheme", 1u32), ("contrast", 5), ("contrast", 0)] {
        client
            .emit_signal(
                None::<&str>,
                OBJECT,
                SETTINGS,
                "SettingChanged",
                &(GROUP, key, OwnedValue::from(value)),
            )
            .unwrap();
    }
    eventually(|| tray.take_contrast() == Some(false));
    eventually(|| tray.take_reduced_motion() == Some(false));
    assert_eq!(tray.take_contrast(), None);
    tray.status(true, false, true);
    let (title, text) = notices
        .recv_timeout(TIMEOUT)
        .expect("notification even without a tray host");
    assert!(title.contains("PadRelay") && text.contains("update"));
    tray.status(false, false, true);

    let (register, names) = mpsc::channel();
    let visible = Arc::new(AtomicBool::new(false));
    let watcher = panel(&visible, &register);
    assert!(!tray.is_active());
    visible.store(true, Ordering::Release);
    watcher
        .emit_signal(
            None::<&str>,
            HOST,
            WATCHER,
            "StatusNotifierHostRegistered",
            &(),
        )
        .unwrap();
    let name = names
        .recv_timeout(TIMEOUT)
        .expect("registration after sign-in");
    eventually(|| tray.is_active());
    let menu =
        zbus::blocking::Proxy::new(&client, name.as_str(), "/MenuBar", "com.canonical.dbusmenu")
            .unwrap();
    let label: OwnedValue = menu.call("GetProperty", &(5i32, "label")).unwrap();
    assert_eq!(String::try_from(label).unwrap(), "Update _available…");
    menu.call::<_, _, ()>("Event", &(6i32, "clicked", OwnedValue::from(0i32), 0u32))
        .unwrap();
    eventually(|| tray.poll() == Some(Command::Firmware));

    visible.store(false, Ordering::Release);
    watcher
        .emit_signal(
            None::<&str>,
            HOST,
            WATCHER,
            "StatusNotifierHostUnregistered",
            &(),
        )
        .unwrap();
    eventually(|| !tray.is_active());
    visible.store(true, Ordering::Release);
    watcher
        .emit_signal(
            None::<&str>,
            HOST,
            WATCHER,
            "StatusNotifierHostRegistered",
            &(),
        )
        .unwrap();
    assert_eq!(names.recv_timeout(TIMEOUT).unwrap(), name);
    eventually(|| tray.is_active());
    watcher.release_name(WATCHER).unwrap();
    eventually(|| !tray.is_active());
    let _replacement = panel(&visible, &register);
    assert_eq!(
        names
            .recv_timeout(TIMEOUT)
            .expect("registration after panel restart"),
        name
    );
    eventually(|| tray.is_active());
    assert!(names.try_recv().is_err(), "registered the icon twice");
    tray.notify("PadRelay", "Test");
    assert_eq!(notices.recv_timeout(TIMEOUT).unwrap().1, "Test");
    drop(tray);
}

#[test]
fn private_tray_session() {
    const CHILD: &str = "PADRELAY_TRAY_SESSION_TEST";
    if std::env::var_os(CHILD).is_some() {
        assert!(std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some());
        return session();
    }
    let scratch = tempfile::tempdir().unwrap();
    let result = std::process::Command::new("dbus-run-session")
        .arg("--")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "private_tray_session"])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env("HOME", scratch.path())
        .env("XDG_RUNTIME_DIR", scratch.path())
        .env(CHILD, "1")
        .output();
    if result
        .as_ref()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        eprintln!("Install dbus-run-session for the private tray test.");
        return;
    }
    let output = result.unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

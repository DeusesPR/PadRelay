//! Native Linux StatusNotifierItem + DBusMenu tray implementation via `zbus`.
//!
//! Compiled with full D-Bus support when the `editor` feature is enabled.
//! Without a StatusNotifierItem host (or without a session D-Bus), `start()`
//! succeeds gracefully in a dormant no-tray state so window minimize remains
//! usable with zero background threads and zero idle CPU.

use super::{Command, TrayState};

#[cfg(feature = "editor")]
mod impl_sni {
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::{self, JoinHandle};

    use zbus::blocking::{Connection, connection::Builder as ConnectionBuilder};
    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    use super::{Command, TrayState};
    use crate::tray::APP_NAME;

    const ICON_PNG_32: &[u8] = include_bytes!("../../../assets/logo/padrelay-32.png");
    const ICON_PNG_128: &[u8] = include_bytes!("../../../assets/logo/padrelay-128.png");

    const SNI_PATH: &str = "/StatusNotifierItem";
    const MENU_PATH: &str = "/MenuBar";
    const WATCHER_SERVICE: &str = "org.kde.StatusNotifierWatcher";
    const WATCHER_PATH: &str = "/StatusNotifierWatcher";
    const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";

    const ID_ROOT: i32 = 0;
    const ID_EDITOR: i32 = 1;
    const ID_TEST: i32 = 2;
    const ID_PLAYERS: i32 = 3;
    const ID_SEP_1: i32 = 4;
    const ID_PLAY: i32 = 5;
    const ID_SEP_2: i32 = 6;
    const ID_UPDATES: i32 = 7;
    const ID_STARTUP: i32 = 8;
    const ID_SEP_3: i32 = 9;
    const ID_QUIT: i32 = 10;
    const ID_INPUT: i32 = 11;

    const ALL_MENU_IDS: [i32; 11] = [
        ID_EDITOR, ID_TEST, ID_PLAYERS, ID_INPUT, ID_SEP_1, ID_PLAY, ID_SEP_2, ID_UPDATES,
        ID_STARTUP, ID_SEP_3, ID_QUIT,
    ];

    static INSTANCE_COUNTER: AtomicUsize = AtomicUsize::new(1);

    pub(super) type IconPixmap = (i32, i32, Vec<u8>);
    type MenuLayoutNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

    fn decode_png_to_argb32(bytes: &[u8]) -> Option<IconPixmap> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().ok()?;
        let buf_len = reader.output_buffer_size()?;
        let mut raw = vec![0u8; buf_len];
        let info = reader.next_frame(&mut raw).ok()?;
        let pixels = &raw[..info.buffer_size()];
        let width = i32::try_from(info.width).ok()?;
        let height = i32::try_from(info.height).ok()?;
        let pixel_count = (info.width as usize).checked_mul(info.height as usize)?;
        let mut argb = Vec::with_capacity(pixel_count.checked_mul(4)?);

        match info.color_type {
            png::ColorType::Rgba => {
                for px in pixels.as_chunks::<4>().0 {
                    argb.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
                }
            }
            png::ColorType::Rgb => {
                for px in pixels.as_chunks::<3>().0 {
                    argb.extend_from_slice(&[0xFF, px[0], px[1], px[2]]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for px in pixels.as_chunks::<2>().0 {
                    argb.extend_from_slice(&[px[1], px[0], px[0], px[0]]);
                }
            }
            png::ColorType::Grayscale => {
                for &g in pixels {
                    argb.extend_from_slice(&[0xFF, g, g, g]);
                }
            }
            png::ColorType::Indexed => return None,
        }

        Some((width, height, argb))
    }

    fn load_embedded_pixmaps() -> Vec<IconPixmap> {
        let mut out = Vec::with_capacity(2);
        if let Some(p32) = decode_png_to_argb32(ICON_PNG_32) {
            out.push(p32);
        }
        if let Some(p128) = decode_png_to_argb32(ICON_PNG_128) {
            out.push(p128);
        }
        out
    }

    const fn menu_id_to_command(id: i32) -> Option<Command> {
        match id {
            ID_EDITOR => Some(Command::Editor),
            ID_TEST => Some(Command::Test),
            ID_PLAYERS => Some(Command::Players),
            ID_INPUT => Some(Command::Input),
            ID_PLAY => Some(Command::Play),
            ID_UPDATES => Some(Command::Updates),
            ID_STARTUP => Some(Command::Startup),
            ID_QUIT => Some(Command::Quit),
            _ => None,
        }
    }

    fn owned_str(s: &str) -> OwnedValue {
        OwnedValue::try_from(Value::from(s)).expect("string OwnedValue")
    }

    fn owned_bool(b: bool) -> OwnedValue {
        OwnedValue::from(b)
    }

    fn owned_i32(v: i32) -> OwnedValue {
        OwnedValue::from(v)
    }

    fn build_item_props(
        id: i32,
        state: TrayState,
        filter: &[String],
    ) -> HashMap<String, OwnedValue> {
        let mut props = HashMap::new();
        let mut insert = |k: &str, v: OwnedValue| {
            if filter.is_empty() || filter.iter().any(|f| f == k) {
                props.insert(k.to_string(), v);
            }
        };

        match id {
            ID_ROOT => {
                insert("children-display", owned_str("submenu"));
            }
            ID_SEP_1 | ID_SEP_2 | ID_SEP_3 => {
                insert("type", owned_str("separator"));
                insert("visible", owned_bool(true));
            }
            ID_EDITOR => {
                insert("label", owned_str("_Open Editor"));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            ID_TEST => {
                insert("label", owned_str("_Test Controller"));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            ID_PLAYERS => {
                insert("label", owned_str("P_layer profiles"));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            ID_INPUT => {
                insert("label", owned_str("Controller _input…"));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            ID_PLAY => {
                insert("label", owned_str("_Play Mode"));
                insert("toggle-type", owned_str("checkmark"));
                insert("toggle-state", owned_i32(i32::from(state.playing)));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            ID_UPDATES => {
                let label = if state.update {
                    "Update _Available…"
                } else {
                    "Check for _Updates"
                };
                insert("label", owned_str(label));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            ID_STARTUP => {
                insert("label", owned_str("_Start at Sign-in"));
                insert("toggle-type", owned_str("checkmark"));
                insert("toggle-state", owned_i32(i32::from(state.startup)));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            ID_QUIT => {
                insert("label", owned_str("_Quit"));
                insert("enabled", owned_bool(true));
                insert("visible", owned_bool(true));
            }
            _ => {}
        }
        props
    }

    fn build_layout_node(
        parent_id: i32,
        recursion_depth: i32,
        state: TrayState,
        filter: &[String],
    ) -> MenuLayoutNode {
        let props = build_item_props(parent_id, state, filter);
        let children = if parent_id == ID_ROOT && recursion_depth != 0 {
            ALL_MENU_IDS
                .iter()
                .map(|&child_id| {
                    let child_props = build_item_props(child_id, state, filter);
                    let child_tuple: MenuLayoutNode = (child_id, child_props, Vec::new());
                    OwnedValue::try_from(Value::from(child_tuple)).expect("menu node OwnedValue")
                })
                .collect()
        } else {
            Vec::new()
        };
        (parent_id, props, children)
    }

    struct Shared {
        state: Mutex<TrayState>,
        revision: AtomicU32,
        tx: mpsc::Sender<Command>,
    }

    struct StatusNotifierItem {
        shared: Arc<Shared>,
        pixmaps: Vec<IconPixmap>,
    }

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl StatusNotifierItem {
        #[zbus(property)]
        fn category(&self) -> &'static str {
            "ApplicationStatus"
        }

        #[zbus(property)]
        fn id(&self) -> &'static str {
            "padrelay-next"
        }

        #[zbus(property)]
        fn title(&self) -> &'static str {
            APP_NAME
        }

        #[zbus(property)]
        fn status(&self) -> &'static str {
            "Active"
        }

        #[zbus(property)]
        fn window_id(&self) -> u32 {
            0
        }

        #[zbus(property)]
        fn icon_name(&self) -> &'static str {
            ""
        }

        #[zbus(property)]
        fn icon_pixmap(&self) -> Vec<IconPixmap> {
            self.pixmaps.clone()
        }

        #[zbus(property)]
        fn overlay_icon_name(&self) -> &'static str {
            ""
        }

        #[zbus(property)]
        fn overlay_icon_pixmap(&self) -> Vec<IconPixmap> {
            Vec::new()
        }

        #[zbus(property)]
        fn attention_icon_name(&self) -> &'static str {
            ""
        }

        #[zbus(property)]
        fn attention_icon_pixmap(&self) -> Vec<IconPixmap> {
            Vec::new()
        }

        #[zbus(property)]
        fn tool_tip(&self) -> (String, Vec<IconPixmap>, String, String) {
            let state = *self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            (
                String::new(),
                Vec::new(),
                APP_NAME.to_string(),
                state.status_summary().to_string(),
            )
        }

        #[zbus(property)]
        fn item_is_menu(&self) -> bool {
            false
        }

        #[zbus(property)]
        fn menu(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from(MENU_PATH).expect("valid menu object path")
        }

        fn activate(&self, _x: i32, _y: i32) {
            let _ = self.shared.tx.send(Command::Editor);
        }

        fn secondary_activate(&self, _x: i32, _y: i32) {
            let _ = self.shared.tx.send(Command::Play);
        }

        fn context_menu(&self, _x: i32, _y: i32) {}

        fn scroll(&self, _delta: i32, _orientation: &str) {}

        #[zbus(signal)]
        async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
    }

    struct DBusMenu {
        shared: Arc<Shared>,
    }

    #[zbus::interface(name = "com.canonical.dbusmenu")]
    impl DBusMenu {
        #[zbus(property)]
        fn version(&self) -> u32 {
            3
        }

        #[zbus(property)]
        fn text_direction(&self) -> &'static str {
            "ltr"
        }

        #[zbus(property)]
        fn status(&self) -> &'static str {
            "normal"
        }

        #[zbus(property)]
        fn icon_theme_path(&self) -> Vec<String> {
            Vec::new()
        }

        fn get_layout(
            &self,
            parent_id: i32,
            recursion_depth: i32,
            property_names: Vec<String>,
        ) -> (u32, MenuLayoutNode) {
            let rev = self.shared.revision.load(Ordering::Acquire);
            let state = *self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let node = build_layout_node(parent_id, recursion_depth, state, &property_names);
            (rev, node)
        }

        fn get_group_properties(
            &self,
            ids: Vec<i32>,
            property_names: Vec<String>,
        ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
            let state = *self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            ids.into_iter()
                .map(|id| (id, build_item_props(id, state, &property_names)))
                .collect()
        }

        fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
            let state = *self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut props = build_item_props(id, state, std::slice::from_ref(&name));
            props
                .remove(&name)
                .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("unknown property {name}")))
        }

        fn event(&self, id: i32, event_id: &str, _data: OwnedValue, _timestamp: u32) {
            if event_id == "clicked"
                && let Some(cmd) = menu_id_to_command(id)
            {
                let _ = self.shared.tx.send(cmd);
            }
        }

        fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
            for (id, event_id, _, _) in events {
                if event_id == "clicked"
                    && let Some(cmd) = menu_id_to_command(id)
                {
                    let _ = self.shared.tx.send(cmd);
                }
            }
            Vec::new()
        }

        fn about_to_show(&self, _id: i32) -> bool {
            false
        }

        fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
            (Vec::new(), Vec::new())
        }

        #[zbus(signal)]
        async fn layout_updated(
            emitter: &SignalEmitter<'_>,
            revision: u32,
            parent: i32,
        ) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn items_properties_updated(
            emitter: &SignalEmitter<'_>,
            updated_props: Vec<(i32, HashMap<String, OwnedValue>)>,
            removed_props: Vec<(i32, Vec<String>)>,
        ) -> zbus::Result<()>;
    }

    enum Action {
        StatusChanged,
        Notify { title: String, body: String },
        Quit,
    }

    fn watcher_has_host(conn: &Connection) -> bool {
        let reply = conn.call_method(
            Some(WATCHER_SERVICE),
            WATCHER_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(WATCHER_IFACE, "IsStatusNotifierHostRegistered"),
        );
        let Ok(msg) = reply else {
            return false;
        };
        let Ok(val) = msg.body().deserialize::<OwnedValue>() else {
            return false;
        };
        bool::try_from(val).unwrap_or(false)
    }

    fn send_freedesktop_notification(conn: &Connection, title: &str, body: &str) {
        let actions: Vec<&str> = Vec::new();
        let hints: HashMap<&str, Value<'_>> = HashMap::new();
        let _ = conn.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(APP_NAME, 0u32, "", title, body, actions, hints, -1i32),
        );
    }

    fn connect_and_register(shared: Arc<Shared>) -> Option<Connection> {
        let seq = INSTANCE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let service_name = format!("org.kde.StatusNotifierItem-{}-{}", std::process::id(), seq);

        let sni = StatusNotifierItem {
            shared: Arc::clone(&shared),
            pixmaps: load_embedded_pixmaps(),
        };
        let menu = DBusMenu { shared };

        let conn = ConnectionBuilder::session()
            .ok()?
            .name(service_name.as_str())
            .ok()?
            .serve_at(SNI_PATH, sni)
            .ok()?
            .serve_at(MENU_PATH, menu)
            .ok()?
            .build()
            .ok()?;

        if !watcher_has_host(&conn) {
            return None;
        }

        if conn
            .call_method(
                Some(WATCHER_SERVICE),
                WATCHER_PATH,
                Some(WATCHER_IFACE),
                "RegisterStatusNotifierItem",
                &(service_name.as_str(),),
            )
            .is_err()
        {
            return None;
        }

        Some(conn)
    }

    fn run_tray_thread(conn: Connection, shared: Arc<Shared>, action_rx: mpsc::Receiver<Action>) {
        // Blocks on `action_rx.recv()` with zero polling and zero idle CPU.
        // Incoming D-Bus method calls are served by zbus's internal reactor.
        while let Ok(action) = action_rx.recv() {
            match action {
                Action::StatusChanged => {
                    let rev = shared.revision.fetch_add(1, Ordering::AcqRel) + 1;
                    if let Ok(iface) = conn
                        .object_server()
                        .interface::<_, StatusNotifierItem>(SNI_PATH)
                    {
                        let _ = zbus::block_on(StatusNotifierItem::new_tool_tip(
                            iface.signal_emitter(),
                        ));
                    }
                    if let Ok(iface) = conn.object_server().interface::<_, DBusMenu>(MENU_PATH) {
                        let _ = zbus::block_on(DBusMenu::layout_updated(
                            iface.signal_emitter(),
                            rev,
                            ID_ROOT,
                        ));
                    }
                }
                Action::Notify { title, body } => {
                    send_freedesktop_notification(&conn, &title, &body);
                }
                Action::Quit => break,
            }
        }
        drop(conn);
    }

    pub(crate) struct LinuxTray {
        rx: mpsc::Receiver<Command>,
        shared: Arc<Shared>,
        action_tx: Option<mpsc::Sender<Action>>,
        thread: Option<JoinHandle<()>>,
    }

    impl LinuxTray {
        pub(crate) fn start() -> Result<Self, String> {
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let shared = Arc::new(Shared {
                state: Mutex::new(TrayState::default()),
                revision: AtomicU32::new(1),
                tx: cmd_tx,
            });

            let Some(conn) = connect_and_register(Arc::clone(&shared)) else {
                // No StatusNotifierItem host (or no session bus): run cleanly
                // in dormant no-tray mode so window minimize stays usable.
                return Ok(Self {
                    rx: cmd_rx,
                    shared,
                    action_tx: None,
                    thread: None,
                });
            };

            let (action_tx, action_rx) = mpsc::channel();
            let thread_shared = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name("padrelay-tray".to_string())
                .spawn(move || run_tray_thread(conn, thread_shared, action_rx))
                .map_err(|e| format!("failed to spawn Linux tray thread: {e}"))?;

            Ok(Self {
                rx: cmd_rx,
                shared,
                action_tx: Some(action_tx),
                thread: Some(handle),
            })
        }

        pub(crate) fn poll(&mut self) -> Option<Command> {
            self.rx.try_recv().ok()
        }

        pub(crate) fn status(&mut self, next: TrayState) {
            let (changed, update_became_true) = {
                let mut guard = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
                let prev = *guard;
                *guard = next;
                (prev != next, !prev.update && next.update)
            };
            if let Some(tx) = &self.action_tx {
                if changed {
                    let _ = tx.send(Action::StatusChanged);
                }
                if update_became_true {
                    let _ = tx.send(Action::Notify {
                        title: APP_NAME.to_string(),
                        body: "An update is available. Open the tray menu to check for updates."
                            .to_string(),
                    });
                }
            }
        }

        pub(crate) fn notify(&mut self, title: &str, body: &str) {
            if let Some(tx) = &self.action_tx {
                let _ = tx.send(Action::Notify {
                    title: title.to_string(),
                    body: body.to_string(),
                });
            }
        }

        pub(crate) fn is_active(&self) -> bool {
            self.action_tx.is_some()
        }
    }

    impl Drop for LinuxTray {
        fn drop(&mut self) {
            if let Some(tx) = self.action_tx.take() {
                let _ = tx.send(Action::Quit);
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn embedded_png_icons_decode_to_argb32() {
            let pixmaps = load_embedded_pixmaps();
            assert_eq!(pixmaps.len(), 2);
            assert_eq!(pixmaps[0].0, 32);
            assert_eq!(pixmaps[0].1, 32);
            assert_eq!(pixmaps[0].2.len(), 32 * 32 * 4);
            assert_eq!(pixmaps[1].0, 128);
            assert_eq!(pixmaps[1].1, 128);
            assert_eq!(pixmaps[1].2.len(), 128 * 128 * 4);
        }

        #[test]
        fn dbusmenu_layout_and_events_emit_expected_commands() {
            let (tx, rx) = mpsc::channel();
            let shared = Arc::new(Shared {
                state: Mutex::new(TrayState {
                    playing: true,
                    startup: true,
                    update: true,
                }),
                revision: AtomicU32::new(2),
                tx,
            });
            let menu = DBusMenu {
                shared: Arc::clone(&shared),
            };

            let (rev, (root_id, root_props, children)) = menu.get_layout(ID_ROOT, -1, Vec::new());
            assert_eq!(rev, 2);
            assert_eq!(root_id, ID_ROOT);
            assert!(root_props.contains_key("children-display"));
            assert_eq!(children.len(), ALL_MENU_IDS.len());

            // Verify toggle-state and dynamic update label.
            let play_state = menu.get_property(ID_PLAY, "toggle-state".into()).unwrap();
            assert_eq!(i32::try_from(play_state).unwrap(), 1);
            let update_label = menu.get_property(ID_UPDATES, "label".into()).unwrap();
            assert_eq!(
                String::try_from(update_label).unwrap(),
                "Update _Available…"
            );

            // Simulate clicks on every command item.
            let dummy = OwnedValue::from(0i32);
            for (id, expected) in [
                (ID_EDITOR, Command::Editor),
                (ID_TEST, Command::Test),
                (ID_PLAYERS, Command::Players),
                (ID_INPUT, Command::Input),
                (ID_PLAY, Command::Play),
                (ID_UPDATES, Command::Updates),
                (ID_STARTUP, Command::Startup),
                (ID_QUIT, Command::Quit),
            ] {
                menu.event(id, "clicked", dummy.try_clone().unwrap(), 0);
                assert_eq!(rx.try_recv().ok(), Some(expected));
            }
            // Non-click events are ignored.
            menu.event(ID_QUIT, "hovered", dummy, 0);
            assert_eq!(rx.try_recv().ok(), None);
        }

        #[test]
        fn sni_activate_and_secondary_activate_emit_commands() {
            let (tx, rx) = mpsc::channel();
            let shared = Arc::new(Shared {
                state: Mutex::new(TrayState::default()),
                revision: AtomicU32::new(1),
                tx,
            });
            let sni = StatusNotifierItem {
                shared,
                pixmaps: Vec::new(),
            };
            sni.activate(0, 0);
            assert_eq!(rx.try_recv().ok(), Some(Command::Editor));
            sni.secondary_activate(0, 0);
            assert_eq!(rx.try_recv().ok(), Some(Command::Play));
            let (_, _, title, desc) = sni.tool_tip();
            assert_eq!(title, APP_NAME);
            assert_eq!(desc, "Idle");
        }
    }
}

#[cfg(feature = "editor")]
pub(crate) use impl_sni::LinuxTray;

#[cfg(not(feature = "editor"))]
pub(crate) struct LinuxTray;

#[cfg(not(feature = "editor"))]
impl LinuxTray {
    pub(crate) fn start() -> Result<Self, String> {
        Ok(Self)
    }

    pub(crate) fn poll(&mut self) -> Option<Command> {
        None
    }

    pub(crate) fn status(&mut self, _next: TrayState) {}

    pub(crate) fn notify(&mut self, _title: &str, _body: &str) {}

    pub(crate) fn is_active(&self) -> bool {
        false
    }
}

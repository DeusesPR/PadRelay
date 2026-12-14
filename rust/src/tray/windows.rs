//! Native Win32 system tray implementation using `Shell_NotifyIconW` (v4).
//!
//! Runs a hidden message window on a dedicated background thread blocked in
//! `GetMessageW` (zero idle CPU, no polling loops, no extra GUI toolkits or
//! third-party crates).

use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use super::{APP_NAME, Command, TrayState};

const ICON_ICO: &[u8] = include_bytes!("../../../assets/logo/padrelay.ico");

type Hwnd = isize;
type HInstance = isize;
type HIcon = isize;
type HMenu = isize;
type HCursor = isize;
type HBrush = isize;
type WParam = usize;
type LParam = isize;
type LResult = isize;

const WM_NULL: u32 = 0x0000;
const WM_DESTROY: u32 = 0x0002;
const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_ENDSESSION: u32 = 0x0016;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_APP: u32 = 0x8000;

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_APP_UPDATE: u32 = WM_APP + 2;
const WM_APP_NOTIFY: u32 = WM_APP + 3;
const WM_APP_QUIT: u32 = WM_APP + 4;

const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;

const NIM_ADD: u32 = 0x0000_0000;
const NIM_MODIFY: u32 = 0x0000_0001;
const NIM_DELETE: u32 = 0x0000_0002;
const NIM_SETVERSION: u32 = 0x0000_0004;

const NOTIFYICON_VERSION_4: u32 = 4;

const NIF_MESSAGE: u32 = 0x0000_0001;
const NIF_ICON: u32 = 0x0000_0002;
const NIF_TIP: u32 = 0x0000_0004;
const NIF_INFO: u32 = 0x0000_0010;
const NIF_SHOWTIP: u32 = 0x0000_0080;

const NIIF_INFO: u32 = 0x0000_0001;
const NIIF_RESPECT_QUIET_TIME: u32 = 0x0000_0080;

const MF_STRING: u32 = 0x0000_0000;
const MF_CHECKED: u32 = 0x0000_0008;
const MF_SEPARATOR: u32 = 0x0000_0800;

const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_NONOTIFY: u32 = 0x0080;
const TPM_RETURNCMD: u32 = 0x0100;
const TPM_BOTTOMALIGN: u32 = 0x0020;

const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;
const LR_DEFAULTCOLOR: u32 = 0x0000_0000;
const IDI_APPLICATION: usize = 32512;

const GWLP_USERDATA: i32 = -21;

const TRAY_ICON_ID: u32 = 1;

const ID_EDITOR: u32 = 1001;
const ID_TEST: u32 = 1002;
const ID_PLAYERS: u32 = 1003;
const ID_PLAY: u32 = 1004;
const ID_UPDATES: u32 = 1005;
const ID_STARTUP: u32 = 1006;
const ID_QUIT: u32 = 1007;
const ID_INPUT: u32 = 1008;

static CLASS_COUNTER: AtomicUsize = AtomicUsize::new(1);

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    w_param: WParam,
    l_param: LParam,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(Hwnd, u32, WParam, LParam) -> LResult,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HInstance,
    h_icon: HIcon,
    h_cursor: HCursor,
    hbr_background: HBrush,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: HIcon,
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    h_wnd: Hwnd,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: HIcon,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: Guid,
    h_balloon_icon: HIcon,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> HInstance;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn UnregisterClassW(lp_class_name: *const u16, h_instance: HInstance) -> i32;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: Hwnd,
        h_menu: HMenu,
        h_instance: HInstance,
        lp_param: *const core::ffi::c_void,
    ) -> Hwnd;
    fn DestroyWindow(h_wnd: Hwnd) -> i32;
    fn DefWindowProcW(h_wnd: Hwnd, msg: u32, w_param: WParam, l_param: LParam) -> LResult;
    fn GetMessageW(
        lp_msg: *mut Msg,
        h_wnd: Hwnd,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> i32;
    fn TranslateMessage(lp_msg: *const Msg) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> LResult;
    fn PostMessageW(h_wnd: Hwnd, msg: u32, w_param: WParam, l_param: LParam) -> i32;
    fn PostQuitMessage(n_exit_code: i32);
    fn RegisterWindowMessageW(lp_string: *const u16) -> u32;
    fn SetWindowLongPtrW(h_wnd: Hwnd, n_index: i32, dw_new_long: isize) -> isize;
    fn GetWindowLongPtrW(h_wnd: Hwnd, n_index: i32) -> isize;
    fn SetForegroundWindow(h_wnd: Hwnd) -> i32;
    fn GetCursorPos(lp_point: *mut Point) -> i32;
    fn CreatePopupMenu() -> HMenu;
    fn AppendMenuW(
        h_menu: HMenu,
        u_flags: u32,
        u_id_new_item: usize,
        lp_new_item: *const u16,
    ) -> i32;
    fn SetMenuDefaultItem(h_menu: HMenu, u_item: u32, f_by_pos: u32) -> i32;
    fn TrackPopupMenuEx(
        h_menu: HMenu,
        u_flags: u32,
        x: i32,
        y: i32,
        h_wnd: Hwnd,
        lptpm: *const core::ffi::c_void,
    ) -> i32;
    fn DestroyMenu(h_menu: HMenu) -> i32;
    fn GetSystemMetrics(n_index: i32) -> i32;
    fn CreateIconFromResourceEx(
        presbits: *const u8,
        dw_res_size: u32,
        f_icon: i32,
        dw_ver: u32,
        cx_desired: i32,
        cy_desired: i32,
        flags: u32,
    ) -> HIcon;
    fn LoadIconW(h_instance: HInstance, lp_icon_name: *const u16) -> HIcon;
    fn DestroyIcon(h_icon: HIcon) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(dw_message: u32, lp_data: *mut NotifyIconDataW) -> i32;
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn copy_utf16_fixed<const N: usize>(dst: &mut [u16; N], s: &str) {
    dst.fill(0);
    if N <= 1 {
        return;
    }
    for (slot, unit) in dst[..N - 1].iter_mut().zip(OsStr::new(s).encode_wide()) {
        *slot = unit;
    }
}

/// Selects the ICO frame slice whose width is closest to `target_px` (preferring
/// the smallest frame >= `target_px` for crisp downscaling).
fn select_ico_frame(ico: &[u8], target_px: u32) -> Option<&[u8]> {
    if ico.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let icon_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || icon_type != 1 || count == 0 {
        return None;
    }
    let dir_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if ico.len() < dir_end {
        return None;
    }

    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..count {
        let base = 6 + i * 16;
        let w = match ico[base] {
            0 => 256u32,
            v => u32::from(v),
        };
        let size =
            u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]])
                as usize;
        let offset = u32::from_le_bytes([
            ico[base + 12],
            ico[base + 13],
            ico[base + 14],
            ico[base + 15],
        ]) as usize;
        let Some(end) = offset.checked_add(size) else {
            continue;
        };
        if size == 0 || end > ico.len() {
            continue;
        }
        let slice = &ico[offset..end];
        let replace = match best {
            None => true,
            Some((bw, _)) => {
                let cur_ge = w >= target_px;
                let best_ge = bw >= target_px;
                match (cur_ge, best_ge) {
                    (true, false) => true,
                    (false, true) => false,
                    (true, true) => w < bw,
                    (false, false) => w > bw,
                }
            }
        };
        if replace {
            best = Some((w, slice));
        }
    }
    best.map(|(_, slice)| slice)
}

fn load_embedded_icon() -> (HIcon, bool) {
    let cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);
    if let Some(frame) = select_ico_frame(ICON_ICO, cx as u32) {
        let hicon = unsafe {
            CreateIconFromResourceEx(
                frame.as_ptr(),
                frame.len() as u32,
                1,
                0x0003_0000,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            )
        };
        if hicon != 0 {
            return (hicon, true);
        }
    }
    let fallback = unsafe { LoadIconW(0, IDI_APPLICATION as *const u16) };
    (fallback, false)
}

const fn menu_id_to_command(id: u32) -> Option<Command> {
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

struct Shared {
    state: Mutex<TrayState>,
    pending_notify: Mutex<Option<(String, String)>>,
    tx: mpsc::Sender<Command>,
}

struct WindowContext {
    shared: Arc<Shared>,
    hicon: HIcon,
    owns_icon: bool,
    taskbar_created_msg: u32,
    icon_added: bool,
}

impl WindowContext {
    fn base_nid(&self, hwnd: Hwnd) -> NotifyIconDataW {
        let mut nid: NotifyIconDataW = unsafe { zeroed() };
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.h_wnd = hwnd;
        nid.u_id = TRAY_ICON_ID;
        nid
    }

    fn add_icon(&mut self, hwnd: Hwnd) -> bool {
        let state = *self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut nid = self.base_nid(hwnd);
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.u_callback_message = WM_TRAY_CALLBACK;
        nid.h_icon = self.hicon;
        copy_utf16_fixed(&mut nid.sz_tip, &state.tooltip());
        if unsafe { Shell_NotifyIconW(NIM_ADD, &mut nid) } == 0 {
            return false;
        }
        nid.u_timeout_or_version = NOTIFYICON_VERSION_4;
        let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &mut nid) };
        self.icon_added = true;
        true
    }

    fn update_tooltip(&self, hwnd: Hwnd) {
        if !self.icon_added {
            return;
        }
        let state = *self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut nid = self.base_nid(hwnd);
        nid.u_flags = NIF_TIP | NIF_SHOWTIP;
        copy_utf16_fixed(&mut nid.sz_tip, &state.tooltip());
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &mut nid) };
    }

    fn show_pending_notify(&self, hwnd: Hwnd) {
        if !self.icon_added {
            return;
        }
        let Some((title, body)) = self
            .shared
            .pending_notify
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let mut nid = self.base_nid(hwnd);
        nid.u_flags = NIF_INFO;
        nid.dw_info_flags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
        copy_utf16_fixed(&mut nid.sz_info_title, &title);
        copy_utf16_fixed(&mut nid.sz_info, &body);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &mut nid) };
    }

    fn remove_icon(&mut self, hwnd: Hwnd) {
        if !self.icon_added {
            return;
        }
        let mut nid = self.base_nid(hwnd);
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &mut nid) };
        self.icon_added = false;
    }

    fn show_menu(&self, hwnd: Hwnd, anchor_wparam: WParam) {
        let state = *self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let hmenu = unsafe { CreatePopupMenu() };
        if hmenu == 0 {
            return;
        }

        let append_item = |flags: u32, id: u32, text: &str| {
            let wide = to_wide(text);
            unsafe {
                AppendMenuW(hmenu, flags, id as usize, wide.as_ptr());
            }
        };
        let append_sep = || unsafe {
            AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
        };

        append_item(MF_STRING, ID_EDITOR, "&Open Editor");
        append_item(MF_STRING, ID_TEST, "&Test Controller");
        append_item(MF_STRING, ID_PLAYERS, "P&layer profiles");
        append_item(MF_STRING, ID_INPUT, "Controller &input…");
        append_sep();
        let play_flags = MF_STRING | if state.playing { MF_CHECKED } else { 0 };
        append_item(play_flags, ID_PLAY, "&Play Mode");
        append_sep();
        let updates_text = if state.update {
            "Update &Available…"
        } else {
            "Check for &Updates"
        };
        append_item(MF_STRING, ID_UPDATES, updates_text);
        let startup_flags = MF_STRING | if state.startup { MF_CHECKED } else { 0 };
        append_item(startup_flags, ID_STARTUP, "&Start at Sign-in");
        append_sep();
        append_item(MF_STRING, ID_QUIT, "&Quit");

        unsafe {
            SetMenuDefaultItem(hmenu, ID_EDITOR, 0);
        }

        let mut pt = Point { x: 0, y: 0 };
        if anchor_wparam != 0 {
            pt.x = (anchor_wparam & 0xFFFF) as i16 as i32;
            pt.y = ((anchor_wparam >> 16) & 0xFFFF) as i16 as i32;
        } else {
            unsafe {
                GetCursorPos(&mut pt);
            }
        }

        unsafe {
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenuEx(
                hmenu,
                TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                hwnd,
                ptr::null(),
            );
            DestroyMenu(hmenu);
            PostMessageW(hwnd, WM_NULL, 0, 0);

            if chosen > 0
                && let Some(cmd) = menu_id_to_command(chosen as u32)
            {
                let _ = self.shared.tx.send(cmd);
            }
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: Hwnd,
    msg: u32,
    w_param: WParam,
    l_param: LParam,
) -> LResult {
    let ctx_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowContext };
    if ctx_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
    }
    let ctx = unsafe { &mut *ctx_ptr };

    if msg == ctx.taskbar_created_msg && ctx.taskbar_created_msg != 0 {
        let _ = ctx.add_icon(hwnd);
        return 0;
    }

    match msg {
        WM_TRAY_CALLBACK => {
            let event = (l_param as usize & 0xFFFF) as u32;
            match event {
                NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP => {
                    let _ = ctx.shared.tx.send(Command::Editor);
                }
                WM_CONTEXTMENU | WM_RBUTTONUP => {
                    ctx.show_menu(hwnd, w_param);
                }
                _ => {}
            }
            0
        }
        WM_APP_UPDATE => {
            ctx.update_tooltip(hwnd);
            ctx.show_pending_notify(hwnd);
            0
        }
        WM_APP_NOTIFY => {
            ctx.show_pending_notify(hwnd);
            0
        }
        WM_APP_QUIT => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if w_param != 0 {
                ctx.remove_icon(hwnd);
            }
            0
        }
        WM_DESTROY => {
            ctx.remove_icon(hwnd);
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

pub(crate) struct WindowsTray {
    rx: mpsc::Receiver<Command>,
    shared: Arc<Shared>,
    hwnd: Hwnd,
    thread: Option<JoinHandle<()>>,
}

impl WindowsTray {
    pub(crate) fn start() -> Result<Self, String> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(TrayState::default()),
            pending_notify: Mutex::new(None),
            tx: cmd_tx,
        });
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<Hwnd, String>>(1);
        let thread_shared = Arc::clone(&shared);

        let handle = thread::Builder::new()
            .name("padrelay-tray".to_string())
            .spawn(move || run_tray_thread(thread_shared, ready_tx))
            .map_err(|e| format!("failed to spawn Windows tray thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(hwnd)) => Ok(Self {
                rx: cmd_rx,
                shared,
                hwnd,
                thread: Some(handle),
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err("Windows tray thread exited during startup".to_string())
            }
        }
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
        if update_became_true {
            let mut n = self
                .shared
                .pending_notify
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *n = Some((
                APP_NAME.to_string(),
                "An update is available. Open the tray menu to check for updates.".to_string(),
            ));
        }
        if changed && self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd, WM_APP_UPDATE, 0, 0);
            }
        }
    }

    pub(crate) fn notify(&mut self, title: &str, body: &str) {
        {
            let mut n = self
                .shared
                .pending_notify
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *n = Some((title.to_string(), body.to_string()));
        }
        if self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd, WM_APP_NOTIFY, 0, 0);
            }
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.hwnd != 0
    }
}

impl Drop for WindowsTray {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd, WM_APP_QUIT, 0, 0);
            }
            self.hwnd = 0;
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn run_tray_thread(shared: Arc<Shared>, ready_tx: mpsc::SyncSender<Result<Hwnd, String>>) {
    let hinstance = unsafe { GetModuleHandleW(ptr::null()) };
    let seq = CLASS_COUNTER.fetch_add(1, Ordering::Relaxed);
    let class_name = to_wide(&format!("PadRelayNextTray_{}_{}", std::process::id(), seq));
    let window_title = to_wide(APP_NAME);

    let wc = WndClassExW {
        cb_size: size_of::<WndClassExW>() as u32,
        style: 0,
        lpfn_wnd_proc: wnd_proc,
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinstance,
        h_icon: 0,
        h_cursor: 0,
        hbr_background: 0,
        lpsz_menu_name: ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: 0,
    };

    if unsafe { RegisterClassExW(&wc) } == 0 {
        let code = unsafe { GetLastError() };
        let _ = ready_tx.send(Err(format!(
            "failed to register tray window class (code {code})"
        )));
        return;
    }

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            hinstance,
            ptr::null(),
        )
    };
    if hwnd == 0 {
        let code = unsafe { GetLastError() };
        unsafe {
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
        let _ = ready_tx.send(Err(format!(
            "failed to create hidden tray window (code {code})"
        )));
        return;
    }

    let (hicon, owns_icon) = load_embedded_icon();
    let taskbar_msg = unsafe { RegisterWindowMessageW(to_wide("TaskbarCreated").as_ptr()) };

    let mut ctx = Box::new(WindowContext {
        shared,
        hicon,
        owns_icon,
        taskbar_created_msg: taskbar_msg,
        icon_added: false,
    });

    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (&mut *ctx as *mut WindowContext) as isize,
        );
    }

    if !ctx.add_icon(hwnd) {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DestroyWindow(hwnd);
            if ctx.owns_icon && ctx.hicon != 0 {
                DestroyIcon(ctx.hicon);
            }
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
        let _ = ready_tx.send(Err("Shell_NotifyIconW(NIM_ADD) failed".to_string()));
        return;
    }

    let _ = ready_tx.send(Ok(hwnd));

    let mut msg: Msg = unsafe { zeroed() };
    while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    ctx.remove_icon(hwnd);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if ctx.owns_icon && ctx.hicon != 0 {
            DestroyIcon(ctx.hicon);
        }
        UnregisterClassW(class_name.as_ptr(), hinstance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notify_icon_data_matches_win32_abi_size() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<NotifyIconDataW>(), 976);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(size_of::<NotifyIconDataW>(), 956);
    }

    #[test]
    fn embedded_ico_selects_expected_frames() {
        let f16 = select_ico_frame(ICON_ICO, 16).expect("16px frame");
        assert!(f16.starts_with(&[0x89, b'P', b'N', b'G']));

        let f32 = select_ico_frame(ICON_ICO, 32).expect("32px frame");
        assert!(f32.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_ne!(f16.len(), f32.len());

        let f256 = select_ico_frame(ICON_ICO, 256).expect("256px frame");
        assert!(f256.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(f256.len() > f32.len());
    }

    #[test]
    fn utf16_fixed_truncates_and_nul_terminates() {
        let mut buf = [0xFFFFu16; 8];
        copy_utf16_fixed(&mut buf, "PadRelay Next");
        assert_eq!(buf[7], 0);
        assert_eq!(String::from_utf16_lossy(&buf[..7]), "PadRela");

        let mut short = [0xFFFFu16; 16];
        copy_utf16_fixed(&mut short, "OK");
        assert_eq!(&short[..3], &[b'O' as u16, b'K' as u16, 0]);
    }

    #[test]
    fn menu_ids_map_to_all_commands() {
        assert_eq!(menu_id_to_command(ID_EDITOR), Some(Command::Editor));
        assert_eq!(menu_id_to_command(ID_TEST), Some(Command::Test));
        assert_eq!(menu_id_to_command(ID_PLAYERS), Some(Command::Players));
        assert_eq!(menu_id_to_command(ID_INPUT), Some(Command::Input));
        assert_eq!(menu_id_to_command(ID_PLAY), Some(Command::Play));
        assert_eq!(menu_id_to_command(ID_UPDATES), Some(Command::Updates));
        assert_eq!(menu_id_to_command(ID_STARTUP), Some(Command::Startup));
        assert_eq!(menu_id_to_command(ID_QUIT), Some(Command::Quit));
        assert_eq!(menu_id_to_command(0), None);
    }
}

//! Native Yes/No questions and notices.
//!
//! On Windows a dialog runs from inside a winit event handler. While that
//! handler runs, winit 0.30 answers every WM_PAINT for the editor window by
//! asking for another one, so the dialog's message loop is never idle. Windows
//! shows a message box only when its loop first goes idle, so the box would
//! stay hidden while a core spins. The dialog here belongs to the editor
//! window, and the editor's paints wait until the dialog closes.

/// Ask a Yes/No question. Only Yes returns true.
pub fn confirm(title: &str, text: &str) -> bool {
    #[cfg(windows)]
    {
        platform::show(title, text, platform::YES_NO) == platform::YES
    }
    #[cfg(not(windows))]
    {
        rfd::MessageDialog::new()
            .set_title(title)
            .set_description(text)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes
    }
}

/// Show a notice with an OK button.
pub fn notice(title: &str, text: &str) {
    #[cfg(windows)]
    platform::show(title, text, platform::OK);
    #[cfg(not(windows))]
    rfd::MessageDialog::new()
        .set_title(title)
        .set_description(text)
        .show();
}

/// Track the editor window, which Slint can replace when it shows it again.
pub fn follow(app: &crate::ui::App) {
    #[cfg(windows)]
    platform::follow(app);
    #[cfg(not(windows))]
    let _ = app;
}

/// Live visible non-iconic editor HWND for anchoring Windows elevation prompts.
pub fn owner_hwnd() -> isize {
    #[cfg(windows)]
    {
        platform::owner_hwnd()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(windows)]
mod platform {
    use std::cell::Cell;

    pub(super) const OK: u32 = 0x0000_0000;
    pub(super) const YES_NO: u32 = 0x0000_0004;
    pub(super) const YES: i32 = 6;
    const ICON_INFORMATION: u32 = 0x0000_0040;
    const WH_MSGFILTER: i32 = -1;
    const MSGF_DIALOGBOX: i32 = 0;
    const MSGF_MESSAGEBOX: i32 = 1;
    const WM_PAINT: u32 = 0x000F;
    const RDW_INTERNALPAINT: u32 = 0x0002;
    const RDW_VALIDATE: u32 = 0x0008;
    const RDW_NOINTERNALPAINT: u32 = 0x0010;

    #[repr(C)]
    struct Msg {
        hwnd: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        x: i32,
        y: i32,
    }

    type Filter = unsafe extern "system" fn(i32, usize, isize) -> isize;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
        fn SetWindowsHookExW(id: i32, filter: Filter, module: isize, thread: u32) -> isize;
        fn UnhookWindowsHookEx(hook: isize) -> i32;
        fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
        fn RedrawWindow(window: isize, rect: *const u8, region: isize, flags: u32) -> i32;
        fn IsWindow(window: isize) -> i32;
        fn IsWindowVisible(window: isize) -> i32;
        fn IsIconic(window: isize) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    thread_local! {
        static EDITOR: Cell<isize> = const { Cell::new(0) };
        static HELD: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn follow(app: &crate::ui::App) {
        use slint::{
            ComponentHandle,
            winit_030::{
                WinitWindowAccessor,
                winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
            },
        };
        let hwnd = app
            .window()
            .with_winit_window(|window| match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            })
            .flatten()
            .unwrap_or(0);
        EDITOR.set(hwnd);
    }

    // Called on the UI thread for each message the dialog's loop takes.
    unsafe extern "system" fn hold_paint(code: i32, wparam: usize, lparam: isize) -> isize {
        let editor = EDITOR.get();
        if (code == MSGF_DIALOGBOX || code == MSGF_MESSAGEBOX) && lparam != 0 && editor != 0 {
            // SAFETY: for these codes lParam points to the MSG being filtered.
            let msg = unsafe { &*(lparam as *const Msg) };
            if msg.message == WM_PAINT && msg.hwnd == editor {
                // SAFETY: the editor window lives on this thread.
                unsafe {
                    RedrawWindow(
                        editor,
                        std::ptr::null(),
                        0,
                        RDW_VALIDATE | RDW_NOINTERNALPAINT,
                    )
                };
                HELD.set(true);
                return 1;
            }
        }
        // SAFETY: passes the filter's own arguments on unchanged.
        unsafe { CallNextHookEx(0, code, wparam, lparam) }
    }

    pub(super) fn owner_hwnd() -> isize {
        let editor = EDITOR.get();
        // SAFETY: these checks only read the state of a window handle.
        if editor != 0
            && unsafe {
                IsWindow(editor) != 0 && IsWindowVisible(editor) != 0 && IsIconic(editor) == 0
            }
        {
            editor
        } else {
            0
        }
    }

    pub(super) fn show(title: &str, text: &str, buttons: u32) -> i32 {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (title, text) = (wide(title), wide(text));
        let editor = EDITOR.get();
        let owner = owner_hwnd();
        // SAFETY: a thread hook with a filter from this module, removed below.
        let hook = unsafe { SetWindowsHookExW(WH_MSGFILTER, hold_paint, 0, GetCurrentThreadId()) };
        // SAFETY: both strings end in a null and outlive the call.
        let answer = unsafe {
            MessageBoxW(
                owner,
                text.as_ptr(),
                title.as_ptr(),
                buttons | ICON_INFORMATION,
            )
        };
        if hook != 0 {
            // SAFETY: the hook was installed above on this thread.
            unsafe { UnhookWindowsHookEx(hook) };
        }
        // Slint waits for the paint it asked for before it asks again.
        // SAFETY: asks for a paint of a window on this thread.
        if HELD.replace(false) && unsafe { IsWindow(editor) } != 0 {
            unsafe { RedrawWindow(editor, std::ptr::null(), 0, RDW_INTERNALPAINT) };
        }
        answer
    }
}

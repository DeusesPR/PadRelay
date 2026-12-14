#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod artwork;
mod display;
mod editor;
use padrelay::instance;
mod popup;
mod raster;
mod ui;
use editor::{Editor, workspace::Workspace};
use padrelay::input::Source;
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arg = std::env::args_os().nth(1);
    if arg.as_deref() == Some(std::ffi::OsStr::new("--relay")) {
        padrelay::relay::serve_args();
        return Ok(());
    }
    let action = arg.as_ref().and_then(|a| a.to_str());
    let handoff = matches!(action, Some("--review-layout" | "--edit-profile"));
    let mut tail = std::env::args_os().skip(2);
    let target = handoff
        .then(|| tail.next().ok_or("Missing editor selection."))
        .transpose()?;
    let mode = if handoff { tail.next() } else { arg.clone() };
    if handoff
        && (tail.next().is_some()
            || mode
                .as_ref()
                .is_some_and(|m| m != "--steam-input" && m != "--offline"))
    {
        return Err("Unexpected editor option.".into());
    }
    // Use the same terminal entry point in the Linux desktop launcher.
    // Windows also ships a console subsystem binary for pipes and scripts.
    if !handoff
        && arg.is_some()
        && !matches!(
            arg.as_ref().and_then(|a| a.to_str()),
            Some("--offline" | "--play" | "--steam-input")
        )
    {
        std::process::exit(padrelay::cli::entry());
    }
    let offline = mode.as_deref() == Some(std::ffi::OsStr::new("--offline"));
    let login = arg.as_deref() == Some(std::ffi::OsStr::new("--play"));
    let source = if offline {
        Source::Direct
    } else if mode.as_deref() == Some(std::ffi::OsStr::new("--steam-input")) {
        Source::Steam
    } else {
        Source::launch()
    };
    let owner = match instance::acquire(offline, !login) {
        Ok(Some(lock)) => Rc::new(lock),
        Ok(None) => return Ok(()),
        Err(e) => {
            let message = if matches!(
                e.kind(),
                std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::WouldBlock
            ) {
                "Quit the running copy of PadRelay before starting PadRelay Next.".to_owned()
            } else {
                format!("Could not start the editor. {e}")
            };
            rfd::MessageDialog::new()
                .set_title("PadRelay Next")
                .set_description(message)
                .show();
            return Ok(());
        }
    };
    let mut draft = Workspace::load().inspect_err(|e| {
        if !offline {
            rfd::MessageDialog::new()
                .set_title("Could not open PadRelay Next")
                .set_description(e)
                .show();
        }
    })?;
    if action == Some("--edit-profile") {
        let requested = target
            .as_ref()
            .and_then(|n| n.to_str())
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| draft.library.profile(*n).is_some())
            .ok_or("The requested profile is no longer available.")?;
        draft.current = requested;
    }
    #[cfg(target_os = "linux")]
    {
        // winit uses this application name for both the Wayland app_id and
        // X11 WM_CLASS. Keep it in sync with the desktop launcher and icon.
        use slint::winit_030::winit::platform::wayland::WindowAttributesExtWayland;
        slint::BackendSelector::new()
            .with_winit_window_attributes_hook(|a| a.with_name("padrelay-next", "padrelay-next"))
            .select()?;
    }
    let w = ui::App::new()?;
    w.on_locate(editor::locate);
    editor::bind_highlights(&w);
    let mut art = artwork::Art::new(&w);
    let state = Rc::new(RefCell::new(Editor::new(&w, draft, offline, source)));
    macro_rules! wire{
        ($callback:ident, |$s:ident,$app:ident $(,$arg:ident)*| $body:expr)=>{{
            let weak=w.as_weak();
            let shared=state.clone();
            w.$callback(move |$($arg),*|{
                if let Some($app)=weak.upgrade() && let Ok(mut $s)=shared.try_borrow_mut(){$body}
            });
        }};
    }
    wire!(on_layout_search, |s, app, text| s
        .layout_search(&app, &text));
    wire!(on_search, |s, app, text| s.search(&app, &text));
    wire!(on_capture, |s, app, text| s.capture(&app, &text));
    wire!(on_gesture, |s, app, kind, x, y, active| s
        .move_input(&app, kind, x, y, active));
    wire!(on_pick, |s, app, i| s.pick(&app, i as usize));
    wire!(on_change, |s, app, k, n| s.change(
        &app,
        k.as_str(),
        n as usize
    ));
    wire!(on_adjust, |s, app, i, n| s.adjust(&app, i as usize, n));
    wire!(on_create, |s, app, name, toggle, ms| if let Err(e) =
        s.create(&app, &name, toggle, ms as u16)
    {
        app.set_hint(e.into())
    });
    wire!(
        on_command,
        |s, app, k| if let Err(e) = s.command(&app, &k) {
            app.set_hint(e.into())
        }
    );
    let weak = w.as_weak();
    let close_state = state.clone();
    w.window().on_close_requested(move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut state) = close_state.try_borrow_mut()
            && state.close_requested(&app)
        {
            return CloseRequestResponse::HideWindow;
        }
        CloseRequestResponse::KeepWindowShown
    });
    if let Some(file) = target.filter(|_| action == Some("--review-layout")) {
        state.borrow_mut().review_layout(&w, file.into());
    } else if login {
        state.borrow_mut().login(&w);
    } else if !offline {
        state.borrow().welcome(&w);
    }
    let timer = Rc::new(Timer::default());
    let control = Rc::downgrade(&timer);
    let requests = owner.clone();
    let weak = w.as_weak();
    let mut placed = false;
    timer.start(TimerMode::Repeated, Duration::from_millis(8), move || {
        if let Some(app) = weak.upgrade()
            && let Ok(mut s) = state.try_borrow_mut()
        {
            if !placed {
                placed = display::first_show(app.window());
            }
            s.tick(&app);
            s.activate(&app, &requests);
            art.tick(&app);
            if let Some(timer) = control.upgrade() {
                let cadence = Duration::from_millis(s.cadence(&app));
                if timer.interval() != cadence {
                    timer.set_interval(cadence);
                }
            }
        }
    });
    w.run()?;
    Ok(())
}

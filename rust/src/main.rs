#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod artwork;
mod display;
mod editor;
mod launch;
use launch::{Access, Launch, Target};
use padrelay::instance;
mod popup;
mod raster;
mod ui;
use editor::{Editor, workspace::Workspace};
use padrelay::input::Source;
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Launch {
        target,
        access,
        after_update,
    } = launch::parse(std::env::args_os().skip(1))?;
    match target {
        Target::Relay => {
            padrelay::relay::serve_args();
            return Ok(());
        }
        Target::Terminal => std::process::exit(padrelay::cli::entry()),
        _ => {}
    }
    let offline = access == Access::Offline;
    let login = target == Target::Play;
    let source = match access {
        Access::Offline => Source::Direct,
        Access::Steam => Source::Steam,
        Access::Detect => Source::launch(),
    };
    let owner = match instance::acquire(offline, !login, after_update) {
        Ok(Some(lock)) => Rc::new(lock),
        Ok(None) => return Ok(()),
        Err(e) => {
            let message = if matches!(
                e.kind(),
                std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::WouldBlock
            ) {
                "Another copy is using the controller. Quit PadRelay Legacy or the other copy of PadRelay, then try again.".to_owned()
            } else {
                format!("Could not start the editor. {e}")
            };
            rfd::MessageDialog::new()
                .set_title("PadRelay")
                .set_description(message)
                .show();
            return Ok(());
        }
    };
    let Some(mut draft) = Workspace::load().inspect_err(|e| {
        if !offline {
            rfd::MessageDialog::new()
                .set_title("Could not open PadRelay")
                .set_description(e)
                .show();
        }
    })?
    else {
        return Ok(());
    };
    if let Target::Profile(index) = target {
        if draft.library.profile(index).is_none() {
            return Err("The requested profile is no longer available.".into());
        }
        draft.current = index;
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
    display::initialize(&w, &draft.store);
    w.on_locate(editor::locate);
    let practice = w.as_weak();
    w.on_practice(move |source, action, test| {
        if let Some(w) = practice.upgrade() {
            editor::practice(&w, source as usize, action as u8, test);
        }
    });
    editor::bind_highlights(&w);
    // Login can run for an entire session without opening the editor. Keep
    // the two preview images and drawing worker lazy on that path.
    let mut art = (!login).then(|| artwork::Art::new(&w));
    let state = Rc::new(RefCell::new(Editor::new(
        &w,
        draft,
        offline,
        source,
        after_update,
    )));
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
            if login {
                // A background sign-in session has no initial window, so
                // its event loop requires an explicit exit on a real Quit.
                let _ = slint::quit_event_loop();
            }
            return CloseRequestResponse::HideWindow;
        }
        CloseRequestResponse::KeepWindowShown
    });
    let mut deferred = false;
    if let Target::Review(file) = target {
        state.borrow_mut().review_layout(&w, file);
    } else if let Target::Sound(file) = target {
        state.borrow_mut().review_sound(&w, file);
    } else if login {
        deferred = state.borrow_mut().login(&w);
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
                placed = display::first_show(app.window(), app.get_open_maximized());
            }
            s.tick(&app);
            s.activate(&app, &requests);
            if art.is_some() || (app.window().is_visible() && !app.window().is_minimized()) {
                art.get_or_insert_with(|| artwork::Art::new(&app))
                    .tick(&app);
            }
            if let Some(timer) = control.upgrade() {
                let cadence = Duration::from_millis(s.cadence(&app));
                if timer.interval() != cadence {
                    timer.set_interval(cadence);
                }
            }
        }
    });
    if deferred {
        slint::run_event_loop_until_quit()?;
        if w.window().is_visible() {
            w.hide()?;
        }
    } else {
        w.run()?;
    }
    Ok(())
}

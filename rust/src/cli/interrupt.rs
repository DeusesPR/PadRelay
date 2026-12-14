//! Only the top-level terminal process handles console interrupts. The
//! relay child sees command-pipe EOF, giving it a chance to release keys,
//! stop rumble and send neutral reports before it exits.
use std::sync::atomic::{AtomicBool, Ordering};

static QUIT: AtomicBool = AtomicBool::new(false);
static RELOAD: AtomicBool = AtomicBool::new(false);

pub(super) fn quit() -> bool {
    QUIT.load(Ordering::Relaxed)
}

pub(super) fn reload() -> bool {
    RELOAD.swap(false, Ordering::Relaxed)
}

pub(super) fn commands() {
    std::thread::spawn(|| {
        let mut reader = std::io::stdin().lock();
        while let Ok(Some(line)) = super::terminal::line(&mut reader) {
            match line.as_str() {
                "quit" | "exit" => break,
                "reload" => RELOAD.store(true, Ordering::Relaxed),
                _ => eprintln!("Use reload or quit."),
            }
        }
        QUIT.store(true, Ordering::Relaxed);
    });
}

#[cfg(unix)]
pub(super) fn install() -> Result<(), String> {
    extern "C" fn interrupt(number: libc::c_int) {
        if number == libc::SIGHUP {
            RELOAD.store(true, Ordering::Relaxed);
        } else {
            QUIT.store(true, Ordering::Relaxed);
        }
    }
    // SAFETY: the process-lifetime handler only updates lock-free flags.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = interrupt as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        for number in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            if libc::sigaction(number, &action, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn install() -> Result<(), String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(callback: extern "system" fn(u32) -> i32, add: i32) -> i32;
    }
    extern "system" fn interrupt(event: u32) -> i32 {
        if event == 0 || event == 1 {
            // Ctrl+C or Ctrl+Break
            QUIT.store(true, Ordering::Relaxed);
            return 1;
        }
        0
    }
    // SAFETY: the callback uses only process-lifetime state.
    if unsafe { SetConsoleCtrlHandler(interrupt, 1) } == 0 {
        let error = std::io::Error::last_os_error();
        // A service or detached launcher might not have a console.
        if error.raw_os_error() != Some(6) {
            return Err(error.to_string());
        }
    }
    Ok(())
}

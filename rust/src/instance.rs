//! One editor owns the controller session. A second launch can only ask that
//! editor to show itself. It cannot load a file, change settings or start play.
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(unix)]
fn while_starting(request: impl Fn() -> bool) -> std::io::Result<()> {
    // The other process may have taken the lock but not yet opened its event.
    for _ in 0..12 {
        if request() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

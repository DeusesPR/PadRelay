//! Single-purpose Linux device access helper, one socket activation per pad.
//! It accepts one open controller descriptor, never a path or a command.
//! No system-wide rules, ACL changes, persisted filters or background daemon.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod device_rule;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod rendezvous;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn main() -> std::io::Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--settle")) {
        linux::settle(false);
        Ok(())
    } else if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--before-access"))
    {
        linux::settle(true);
        Ok(())
    } else {
        linux::serve()
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn main() {
    eprintln!("This helper is only used by Linux x86-64 desktop packages.");
}

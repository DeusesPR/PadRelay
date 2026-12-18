//! Console entry point for PowerShell, shell scripts and headless sessions.
fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--sign-in-service")
    {
        std::process::exit(padrelay::signin::serve());
    }
    if std::env::args_os().nth(1).is_some_and(|s| s == "--relay") {
        padrelay::relay::serve_args();
        return;
    }
    std::process::exit(padrelay::cli::entry());
}

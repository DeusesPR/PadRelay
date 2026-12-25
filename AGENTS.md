# PadRelay

- The current desktop app lives in `rust/`. Keep the legacy Go version separate.
- Run `cargo test --locked --manifest-path rust/Cargo.toml` from the repository root. The desktop build uses the default editor feature. The packaged CLI also builds without default features.
- Use the offline editor and a temporary profile for UI checks. Avoid changing the host's wake settings, startup entry or sign-in service in automated tests.
- Keep sign-in isolated. Never load a user's launch target, layout or macros in the privileged service. Settings shared with other users must not carry local startup commands.

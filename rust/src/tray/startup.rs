//! Cross-platform opt-in sign-in startup management for PadRelay.
//!
//! - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value
//!   `"PadRelay Next"`, command `"<exe>" --play` via native `advapi32` calls.
//! - Linux: `$XDG_CONFIG_HOME/autostart/padrelay-next.desktop` (defaulting to
//!   `$HOME/.config/autostart/padrelay-next.desktop`), with Freedesktop
//!   Desktop Entry quoting for spaces/special characters and an explicit
//!   `X-PadRelay-Next=true` ownership marker.
//!
//! Entries are written directly and unrelated sign-in commands are preserved.

use std::path::Path;
#[cfg(any(target_os = "linux", test))]
use std::path::PathBuf;

#[cfg(any(target_os = "linux", test))]
use super::APP_NAME;
use super::LOGIN_FLAG;

#[cfg(windows)]
pub(crate) const WINDOWS_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
// Keep the original value name across upgrades. "PadRelay" belongs to Legacy.
#[cfg(any(windows, test))]
pub(crate) const WINDOWS_VALUE_NAME: &str = "PadRelay Next";

#[cfg(any(target_os = "linux", test))]
pub(crate) const LINUX_DESKTOP_FILENAME: &str = "padrelay-next.desktop";
#[cfg(any(target_os = "linux", test))]
const LINUX_OWNER_MARKER: &str = "X-PadRelay-Next=true";

pub(crate) fn startup_enabled() -> bool {
    #[cfg(windows)]
    {
        windows_impl::startup_enabled()
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::startup_enabled()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

pub(crate) fn set_startup(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_impl::set_startup(enabled)
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::set_startup(enabled)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = enabled;
        Err("sign-in startup is not supported on this platform".to_string())
    }
}

// ---------------------------------------------------------------------------
// Shared validation and formatting helpers (tested on all platforms)
// ---------------------------------------------------------------------------

#[cfg(any(windows, test))]
pub(crate) fn format_windows_command(exe: &Path) -> Result<String, String> {
    let raw = exe
        .to_str()
        .ok_or_else(|| "executable path is not valid UTF-8".to_string())?;
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if trimmed.is_empty() {
        return Err("executable path is empty".to_string());
    }
    if trimmed
        .chars()
        .any(|c| c == '\0' || c == '\r' || c == '\n' || c == '"')
    {
        return Err("executable path contains invalid characters".to_string());
    }
    Ok(format!("\"{trimmed}\" {LOGIN_FLAG}"))
}

// Treat a moved install as inactive. An explicit opt-in can retarget an
// older Next shortcut, but disabling this copy must never remove another.
#[cfg(any(windows, test))]
fn registered_windows_path(value: &str) -> Option<&str> {
    let prefix = value.trim().strip_suffix(LOGIN_FLAG)?;
    if !prefix.ends_with(|c: char| c.is_ascii_whitespace()) {
        return None;
    }
    let raw = prefix.trim();
    let path = if let Some(quoted) = raw.strip_prefix('"') {
        quoted.strip_suffix('"')?
    } else if !raw.chars().any(char::is_whitespace) {
        raw
    } else {
        return None;
    };
    (!path.is_empty() && !path.contains('"')).then_some(path)
}

#[cfg(any(windows, test))]
fn same_windows_exe(value: &str, exe: &Path) -> bool {
    registered_windows_path(value)
        .zip(exe.to_str())
        .is_some_and(|(path, exe)| {
            path.eq_ignore_ascii_case(exe.strip_prefix(r"\\?\").unwrap_or(exe))
        })
}

/// Quotes an executable path for a Freedesktop `.desktop` `Exec=` key.
///
/// Follows the Desktop Entry Specification (both string-level escaping and
/// `Exec` argument quoting, plus `%` -> `%%` field-code escaping).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn quote_desktop_exec_arg(exe: &Path) -> Result<String, String> {
    let s = exe
        .to_str()
        .ok_or_else(|| "executable path is not valid UTF-8".to_string())?;
    if s.is_empty() {
        return Err("executable path is empty".to_string());
    }
    if !s.starts_with('/') {
        return Err("executable path must be absolute".to_string());
    }
    if s.chars().any(char::is_control) {
        return Err("executable path contains control characters".to_string());
    }

    const RESERVED: &[char] = &[
        ' ', '\t', '"', '\'', '\\', '>', '<', '~', '|', '&', ';', '$', '*', '?', '#', '(', ')', '`',
    ];
    let needs_quotes = s.chars().any(|c| RESERVED.contains(&c));

    let mut out = String::with_capacity(s.len() + 8);
    if needs_quotes {
        out.push('"');
    }
    for ch in s.chars() {
        match ch {
            '%' => out.push_str("%%"),
            // Inside Exec quotes, `"`, `` ` ``, `$`, `\` require a backslash,
            // and in `.desktop` string values `\` itself must be doubled.
            '\\' if needs_quotes => out.push_str("\\\\\\\\"),
            '"' | '`' | '$' if needs_quotes => {
                out.push_str("\\\\");
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    if needs_quotes {
        out.push('"');
    }
    Ok(out)
}

#[cfg(any(target_os = "linux", test))]
fn format_desktop_entry(exe: &Path) -> Result<String, String> {
    let quoted = quote_desktop_exec_arg(exe)?;
    // GIO checks argv[0] before expanding %% field codes. In a portable
    // folder such as "100% Games", keep the path in a literal argument.
    let prefix = if quoted.contains('%') {
        // env interprets any argument containing '=' as an assignment.
        if quoted.contains('=') {
            return Err(
                "To start at sign-in, choose an app path without a combination of % and =."
                    .to_string(),
            );
        }
        ENV_PREFIX
    } else {
        ""
    };
    // TryExec is a desktop string, not a command. Its spaces and percent
    // signs are literal. Desktops skip login after the app is uninstalled.
    let installed = exe.to_string_lossy().replace('\\', r"\\");
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name={APP_NAME}\n\
         Comment=Steam Controller standalone remapper\n\
         TryExec={installed}\n\
         Exec={prefix}{quoted} {LOGIN_FLAG}\n\
         Icon=padrelay-next\n\
         Terminal=false\n\
         StartupNotify=false\n\
         X-GNOME-Autostart-enabled=true\n\
         {LINUX_OWNER_MARKER}\n"
    ))
}

#[cfg(any(target_os = "linux", test))]
const ENV_PREFIX: &str = "/usr/bin/env -- ";

#[cfg(any(target_os = "linux", test))]
struct DesktopLogin<'a> {
    program: &'a str,
    enabled: bool,
}

#[cfg(any(target_os = "linux", test))]
impl<'a> DesktopLogin<'a> {
    fn parse(contents: &'a str) -> Option<Self> {
        let mut active = false;
        let mut marker = false;
        let mut name = false;
        let mut program = None;
        let mut enabled = true;
        for line in contents.lines().map(str::trim) {
            if line.starts_with('[') && line.ends_with(']') {
                active = line == "[Desktop Entry]";
                continue;
            }
            if !active {
                continue;
            }
            if line == LINUX_OWNER_MARKER {
                marker = true;
            } else if let Some(value) = line.strip_prefix("Name=") {
                // The marker and executable checks still apply to older previews.
                name = matches!(value, APP_NAME | "PadRelay Next");
            } else if let Some(value) = line.strip_prefix("Exec=") {
                if program.is_some() {
                    return None;
                }
                let command = value.strip_prefix(ENV_PREFIX).unwrap_or(value);
                let path = command.strip_suffix(LOGIN_FLAG)?.strip_suffix(' ')?;
                if !path.trim_matches('"').starts_with('/') {
                    return None;
                }
                program = Some(path);
            } else if line.eq_ignore_ascii_case("Hidden=true")
                || line.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
            {
                enabled = false;
            }
        }
        (name && marker).then_some(Self {
            program: program?,
            enabled,
        })
    }

    fn points_to(&self, exe: &Path) -> bool {
        quote_desktop_exec_arg(exe).is_ok_and(|exe| self.program == exe)
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn resolve_xdg_autostart_path(
    xdg_config_home: Option<&str>,
    home: Option<&str>,
) -> Result<PathBuf, String> {
    let base = match xdg_config_home {
        Some(dir) if !dir.is_empty() && dir.starts_with('/') => PathBuf::from(dir),
        _ => {
            let h = home.filter(|s| !s.is_empty()).ok_or_else(|| {
                "HOME is not set; cannot locate XDG autostart directory".to_string()
            })?;
            PathBuf::from(h).join(".config")
        }
    };
    Ok(base.join("autostart").join(LINUX_DESKTOP_FILENAME))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn linux_startup_enabled_at(path: &Path, exe: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() || meta.len() > 64 * 1024 {
        return false;
    }
    std::fs::read_to_string(path)
        .map(|s| DesktopLogin::parse(&s).is_some_and(|entry| entry.enabled && entry.points_to(exe)))
        .unwrap_or(false)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn linux_set_startup_at(path: &Path, exe: &Path, enabled: bool) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_file() || meta.len() > 64 * 1024 {
                return Err("Expected a small, regular sign-in file.".to_string());
            }
            let existing = std::fs::read_to_string(path)
                .map_err(|e| format!("failed to read existing autostart entry: {e}"))?;
            if !DesktopLogin::parse(&existing).is_some_and(|entry| enabled || entry.points_to(exe))
            {
                return Err(
                    "The sign-in entry belongs to another app or copy. It was left unchanged."
                        .to_string(),
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !enabled {
                return Ok(());
            }
        }
        Err(e) => return Err(format!("failed to inspect autostart entry: {e}")),
    }

    if !enabled {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("failed to remove autostart entry: {e}")),
        };
    }

    let content = format_desktop_entry(exe)?;
    let parent = path
        .parent()
        .ok_or_else(|| "invalid autostart file path".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create autostart directory: {e}"))?;

    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("Could not prepare the sign-in file. {e}"))?;
    file.write_all(content.as_bytes())
        .and_then(|_| file.as_file().sync_all())
        .map_err(|e| format!("Could not save the sign-in file. {e}"))?;
    file.persist(path)
        .map_err(|e| format!("Could not update the sign-in file. {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Windows registry backend trait + native advapi32 implementation
// ---------------------------------------------------------------------------

#[cfg(any(windows, test))]
pub(crate) trait RunRegistry {
    fn get_string(&self, name: &str) -> Result<Option<String>, String>;
    fn set_string(&mut self, name: &str, value: &str) -> Result<(), String>;
    fn delete_value(&mut self, name: &str) -> Result<(), String>;
}

#[cfg(any(windows, test))]
pub(crate) fn windows_startup_enabled_with<R: RunRegistry>(
    reg: &R,
    current_exe: Option<&Path>,
) -> bool {
    match reg.get_string(WINDOWS_VALUE_NAME) {
        Ok(Some(val)) => current_exe.is_some_and(|exe| same_windows_exe(&val, exe)),
        _ => false,
    }
}

#[cfg(any(windows, test))]
pub(crate) fn windows_set_startup_with<R: RunRegistry>(
    reg: &mut R,
    exe: &Path,
    enabled: bool,
) -> Result<(), String> {
    if let Some(existing) = reg.get_string(WINDOWS_VALUE_NAME)?
        && !same_windows_exe(&existing, exe)
    {
        let other_copy = registered_windows_path(&existing)
            .and_then(|path| path.rsplit(['\\', '/']).next())
            .is_some_and(|name| name.eq_ignore_ascii_case("PadRelay-Next.exe"));
        if !enabled || !other_copy {
            return Err(
                "The sign-in entry belongs to another app or copy. It was left unchanged.".into(),
            );
        }
    }
    if !enabled {
        return reg.delete_value(WINDOWS_VALUE_NAME);
    }
    let cmd = format_windows_command(exe)?;
    reg.set_string(WINDOWS_VALUE_NAME, &cmd)
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    type HKey = *mut core::ffi::c_void;
    const HKEY_CURRENT_USER: HKey = (-2147483647isize) as HKey; // 0x8000_0001
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            h_key: HKey,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut HKey,
        ) -> i32;
        fn RegCreateKeyExW(
            h_key: HKey,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *const core::ffi::c_void,
            phk_result: *mut HKey,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegQueryValueExW(
            h_key: HKey,
            lp_value_name: *const u16,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            h_key: HKey,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(h_key: HKey, lp_value_name: *const u16) -> i32;
        fn RegCloseKey(h_key: HKey) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    struct KeyGuard(HKey);
    impl Drop for KeyGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    RegCloseKey(self.0);
                }
            }
        }
    }

    pub(in crate::tray) struct Hkcu(pub(in crate::tray) &'static str);

    impl Hkcu {
        fn open(&self, access: u32, create: bool) -> Result<Option<KeyGuard>, String> {
            let subkey = to_wide(self.0);
            let mut hkey: HKey = ptr::null_mut();
            let rc = unsafe {
                if create {
                    RegCreateKeyExW(
                        HKEY_CURRENT_USER,
                        subkey.as_ptr(),
                        0,
                        ptr::null(),
                        0,
                        access,
                        ptr::null(),
                        &mut hkey,
                        ptr::null_mut(),
                    )
                } else {
                    RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, access, &mut hkey)
                }
            };
            if rc == ERROR_FILE_NOT_FOUND && !create {
                return Ok(None);
            }
            if rc != ERROR_SUCCESS {
                return Err(format!(
                    "failed to open Windows startup settings (code {rc})"
                ));
            }
            Ok(Some(KeyGuard(hkey)))
        }
    }

    impl RunRegistry for Hkcu {
        fn get_string(&self, name: &str) -> Result<Option<String>, String> {
            let Some(guard) = self.open(KEY_QUERY_VALUE, false)? else {
                return Ok(None);
            };
            let wide_name = to_wide(name);
            let mut ty: u32 = 0;
            let mut len: u32 = 0;
            let rc = unsafe {
                RegQueryValueExW(
                    guard.0,
                    wide_name.as_ptr(),
                    ptr::null_mut(),
                    &mut ty,
                    ptr::null_mut(),
                    &mut len,
                )
            };
            if rc == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if rc != ERROR_SUCCESS {
                return Err(format!("failed to query Windows Run entry (code {rc})"));
            }
            if ty != REG_SZ && ty != REG_EXPAND_SZ {
                return Err("Windows Run entry has unexpected registry value type".to_string());
            }
            let word_len = (len as usize).div_ceil(2);
            let mut buf = vec![0u16; word_len];
            let mut actual_len = (buf.len() * 2) as u32;
            let rc = unsafe {
                RegQueryValueExW(
                    guard.0,
                    wide_name.as_ptr(),
                    ptr::null_mut(),
                    &mut ty,
                    buf.as_mut_ptr().cast::<u8>(),
                    &mut actual_len,
                )
            };
            if rc != ERROR_SUCCESS {
                return Err(format!("failed to read Windows Run entry (code {rc})"));
            }
            let valid_words = (actual_len as usize / 2).min(buf.len());
            let slice = &buf[..valid_words];
            let trimmed = match slice.iter().position(|&w| w == 0) {
                Some(nul) => &slice[..nul],
                None => slice,
            };
            Ok(Some(String::from_utf16_lossy(trimmed)))
        }

        fn set_string(&mut self, name: &str, value: &str) -> Result<(), String> {
            let guard = self
                .open(KEY_SET_VALUE, true)?
                .ok_or_else(|| "failed to create Windows Run registry key".to_string())?;
            let wide_name = to_wide(name);
            let wide_val = to_wide(value);
            let byte_len = (wide_val.len() * 2) as u32;
            let rc = unsafe {
                RegSetValueExW(
                    guard.0,
                    wide_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide_val.as_ptr().cast::<u8>(),
                    byte_len,
                )
            };
            if rc != ERROR_SUCCESS {
                return Err(format!("failed to write Windows Run entry (code {rc})"));
            }
            Ok(())
        }

        fn delete_value(&mut self, name: &str) -> Result<(), String> {
            let Some(guard) = self.open(KEY_SET_VALUE, false)? else {
                return Ok(());
            };
            let wide_name = to_wide(name);
            let rc = unsafe { RegDeleteValueW(guard.0, wide_name.as_ptr()) };
            if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!("failed to remove Windows Run entry (code {rc})"))
            }
        }
    }

    pub(super) fn startup_enabled() -> bool {
        let exe = std::env::current_exe().ok();
        windows_startup_enabled_with(&Hkcu(WINDOWS_RUN_KEY), exe.as_deref())
    }

    pub(super) fn set_startup(enabled: bool) -> Result<(), String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("failed to resolve current executable path: {e}"))?;
        let mut reg = Hkcu(WINDOWS_RUN_KEY);
        windows_set_startup_with(&mut reg, &exe, enabled)
    }
}

#[cfg(windows)]
pub(super) use windows_impl::Hkcu;

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;

    fn autostart_path() -> Result<PathBuf, String> {
        let xdg = std::env::var("XDG_CONFIG_HOME").ok();
        let home = std::env::var("HOME").ok();
        resolve_xdg_autostart_path(xdg.as_deref(), home.as_deref())
    }

    pub(super) fn startup_enabled() -> bool {
        match (autostart_path(), std::env::current_exe()) {
            (Ok(path), Ok(exe)) => linux_startup_enabled_at(&path, &exe),
            _ => false,
        }
    }

    pub(super) fn set_startup(enabled: bool) -> Result<(), String> {
        let path = autostart_path()?;
        let exe = std::env::current_exe()
            .map_err(|e| format!("failed to resolve current executable path: {e}"))?;
        linux_set_startup_at(&path, &exe, enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeRegistry {
        values: HashMap<String, String>,
    }

    impl RunRegistry for FakeRegistry {
        fn get_string(&self, name: &str) -> Result<Option<String>, String> {
            Ok(self.values.get(name).cloned())
        }

        fn set_string(&mut self, name: &str, value: &str) -> Result<(), String> {
            self.values.insert(name.to_string(), value.to_string());
            Ok(())
        }

        fn delete_value(&mut self, name: &str) -> Result<(), String> {
            self.values.remove(name);
            Ok(())
        }
    }

    #[test]
    fn windows_command_formatting_and_validation() {
        let exe = Path::new(r"C:\Program Files\PadRelay Next\padrelay.exe");
        assert_eq!(
            format_windows_command(exe).unwrap(),
            r#""C:\Program Files\PadRelay Next\padrelay.exe" --play"#
        );

        let extended = Path::new(r"\\?\C:\Users\Test User\padrelay.exe");
        assert_eq!(
            format_windows_command(extended).unwrap(),
            r#""C:\Users\Test User\padrelay.exe" --play"#
        );

        assert!(format_windows_command(Path::new(r#"C:\bad"path\padrelay.exe"#)).is_err());
        assert!(format_windows_command(Path::new("C:\\bad\npath\\padrelay.exe")).is_err());
    }

    #[test]
    fn windows_sign_in_points_to_this_copy_only() {
        let mut reg = FakeRegistry::default();
        let installed = Path::new(r"C:\Apps\PadRelay Next\PadRelay-Next.exe");
        let portable = Path::new(r"C:\Arcade\PadRelay-Next.exe");
        windows_set_startup_with(&mut reg, installed, true).unwrap();
        assert!(!windows_startup_enabled_with(&reg, Some(portable)));
        assert!(windows_set_startup_with(&mut reg, portable, false).is_err());
        assert!(windows_startup_enabled_with(&reg, Some(installed)));

        // Opting in again deliberately moves login to the portable build.
        windows_set_startup_with(&mut reg, portable, true).unwrap();
        assert!(windows_startup_enabled_with(&reg, Some(portable)));
        assert!(!windows_startup_enabled_with(&reg, Some(installed)));
        for other in [
            r#""C:\Apps\padrelay-helper.exe" --play"#,
            r#""C:\Apps\PadRelay-Next.exe" --data "C:\Other\PadRelay-Next.exe" --play"#,
            r#"C:\Windows\notepad.exe C:\Apps\PadRelay-Next.exe --play"#,
        ] {
            reg.values.insert(WINDOWS_VALUE_NAME.into(), other.into());
            assert!(!windows_startup_enabled_with(&reg, Some(installed)));
            assert!(windows_set_startup_with(&mut reg, installed, true).is_err());
            assert_eq!(reg.values[WINDOWS_VALUE_NAME], other);
        }
    }

    #[test]
    fn linux_sign_in_tracks_moved_copies_and_retains_desktop_overrides() {
        let temp = tempfile::tempdir().unwrap();
        let entry = temp.path().join("padrelay-next.desktop");
        let installed = Path::new("/usr/lib/padrelay-next/padrelay-next");
        let portable = Path::new(r"/opt/100% fun/dev\test/padrelay-next");
        linux_set_startup_at(&entry, installed, true).unwrap();
        assert!(!linux_startup_enabled_at(&entry, portable));
        assert!(linux_set_startup_at(&entry, portable, false).is_err());
        assert!(linux_startup_enabled_at(&entry, installed));

        linux_set_startup_at(&entry, portable, true).unwrap();
        let text = std::fs::read_to_string(&entry).unwrap();
        assert!(text.contains(r"TryExec=/opt/100% fun/dev\\test/padrelay-next"));
        assert!(
            text.contains(
                r#"Exec=/usr/bin/env -- "/opt/100%% fun/dev\\\\test/padrelay-next" --play"#
            )
        );
        assert!(linux_startup_enabled_at(&entry, portable));
        assert!(!linux_startup_enabled_at(&entry, installed));
        for disabled in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            std::fs::write(&entry, format!("{text}{disabled}\n")).unwrap();
            assert!(!linux_startup_enabled_at(&entry, portable));
        }
        // The previous version did not include TryExec.
        let earlier = text
            .replace(ENV_PREFIX, "")
            .lines()
            .filter(|line| !line.starts_with("TryExec="))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&entry, &earlier).unwrap();
        assert!(linux_startup_enabled_at(&entry, portable));
        linux_set_startup_at(&entry, portable, false).unwrap();

        // A matching display name alone does not establish ownership.
        let other = earlier.replace(LINUX_OWNER_MARKER, "");
        std::fs::write(&entry, &other).unwrap();
        assert!(linux_set_startup_at(&entry, portable, true).is_err());
        assert!(linux_set_startup_at(&entry, portable, false).is_err());
        assert_eq!(std::fs::read_to_string(&entry).unwrap(), other);
    }

    #[test]
    fn windows_fake_registry_opt_in_and_ownership_protection() {
        let mut reg = FakeRegistry::default();
        let exe = Path::new(r"C:\Apps\PadRelay Next\padrelay.exe");

        // Unrelated legacy entry stays untouched.
        reg.values.insert(
            "PadRelay".to_string(),
            r#""C:\Old\PadRelay.exe" --steam.wait-for-login"#.to_string(),
        );
        assert!(!windows_startup_enabled_with(&reg, Some(exe)));

        // Enable writes only "PadRelay Next" with --play.
        assert_eq!(WINDOWS_VALUE_NAME, "PadRelay Next");
        windows_set_startup_with(&mut reg, exe, true).unwrap();
        assert!(windows_startup_enabled_with(&reg, Some(exe)));
        assert_eq!(
            reg.values.get(WINDOWS_VALUE_NAME).map(String::as_str),
            Some(r#""C:\Apps\PadRelay Next\padrelay.exe" --play"#)
        );
        assert!(reg.values.contains_key("PadRelay"));

        // Disable removes only "PadRelay Next".
        windows_set_startup_with(&mut reg, exe, false).unwrap();
        assert!(!windows_startup_enabled_with(&reg, Some(exe)));
        assert!(!reg.values.contains_key(WINDOWS_VALUE_NAME));
        assert!(reg.values.contains_key("PadRelay"));

        // Refuses to overwrite or remove an unrelated command under the same name.
        reg.values.insert(
            WINDOWS_VALUE_NAME.to_string(),
            r#""C:\Windows\System32\notepad.exe""#.to_string(),
        );
        assert!(!windows_startup_enabled_with(&reg, Some(exe)));
        assert!(windows_set_startup_with(&mut reg, exe, true).is_err());
        assert!(windows_set_startup_with(&mut reg, exe, false).is_err());
        assert_eq!(
            reg.values.get(WINDOWS_VALUE_NAME).map(String::as_str),
            Some(r#""C:\Windows\System32\notepad.exe""#)
        );
    }

    #[test]
    fn linux_desktop_exec_quoting_handles_spaces_and_specials() {
        assert_eq!(
            quote_desktop_exec_arg(Path::new("/usr/bin/padrelay")).unwrap(),
            "/usr/bin/padrelay"
        );
        assert_eq!(
            quote_desktop_exec_arg(Path::new("/home/my user/PadRelay Next/padrelay")).unwrap(),
            r#""/home/my user/PadRelay Next/padrelay""#
        );
        assert_eq!(
            quote_desktop_exec_arg(Path::new("/opt/100% fun/a$b/padrelay")).unwrap(),
            r#""/opt/100%% fun/a\\$b/padrelay""#
        );
        assert!(quote_desktop_exec_arg(Path::new("relative/padrelay")).is_err());
        assert!(quote_desktop_exec_arg(Path::new("/tmp/bad\nexec")).is_err());
    }

    #[test]
    fn linux_xdg_autostart_path_resolution() {
        assert_eq!(
            resolve_xdg_autostart_path(Some("/tmp/xdg"), Some("/home/u")).unwrap(),
            PathBuf::from("/tmp/xdg/autostart/padrelay-next.desktop")
        );
        // Relative XDG_CONFIG_HOME is ignored per XDG spec.
        assert_eq!(
            resolve_xdg_autostart_path(Some("relative/dir"), Some("/home/u")).unwrap(),
            PathBuf::from("/home/u/.config/autostart/padrelay-next.desktop")
        );
        assert_eq!(
            resolve_xdg_autostart_path(None, Some("/home/u")).unwrap(),
            PathBuf::from("/home/u/.config/autostart/padrelay-next.desktop")
        );
        assert!(resolve_xdg_autostart_path(None, None).is_err());
    }

    #[test]
    fn linux_temp_dir_autostart_lifecycle_and_ownership_protection() {
        let dir = tempfile::tempdir().unwrap();
        let desktop_path = dir.path().join("autostart").join(LINUX_DESKTOP_FILENAME);
        let other_path = dir.path().join("autostart").join("other-app.desktop");
        let exe = Path::new("/opt/PadRelay Next/padrelay");

        std::fs::create_dir_all(dir.path().join("autostart")).unwrap();
        std::fs::write(
            &other_path,
            "[Desktop Entry]\nName=Other\nExec=/usr/bin/other\n",
        )
        .unwrap();

        assert!(!linux_startup_enabled_at(&desktop_path, exe));

        linux_set_startup_at(&desktop_path, exe, true).unwrap();
        assert!(linux_startup_enabled_at(&desktop_path, exe));
        let written = std::fs::read_to_string(&desktop_path).unwrap();
        assert!(written.contains(r#"Exec="/opt/PadRelay Next/padrelay" --play"#));
        assert!(written.contains(LINUX_OWNER_MARKER));
        assert!(written.lines().any(|line| line == "Name=PadRelay"));

        // An upgrade should still find and disable an existing preview entry.
        let old = written.replace("Name=PadRelay\n", "Name=PadRelay Next\n");
        std::fs::write(&desktop_path, &old).unwrap();
        assert!(linux_startup_enabled_at(&desktop_path, exe));
        assert!(!linux_startup_enabled_at(
            &desktop_path,
            Path::new("/opt/other")
        ));
        assert!(DesktopLogin::parse(&old.replace(LINUX_OWNER_MARKER, "")).is_none());

        // Disable removes only this installation's file.
        linux_set_startup_at(&desktop_path, exe, false).unwrap();
        assert!(!linux_startup_enabled_at(&desktop_path, exe));
        assert!(!desktop_path.exists());
        assert!(other_path.exists());

        // Refuses to overwrite or delete an unrelated file at the same path.
        std::fs::write(
            &desktop_path,
            "[Desktop Entry]\nType=Application\nName=Something Else\nExec=/usr/bin/other\n",
        )
        .unwrap();
        assert!(!linux_startup_enabled_at(&desktop_path, exe));
        assert!(linux_set_startup_at(&desktop_path, exe, true).is_err());
        assert!(linux_set_startup_at(&desktop_path, exe, false).is_err());
        assert!(desktop_path.exists());
    }
}

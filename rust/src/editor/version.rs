//! Only a validated release page or the fixed Steam Settings link may open externally.
use super::{App, Editor};
use padrelay::updates::Updates;

const STEAM_SETTINGS: &str = "steam://open/settings";

pub(super) struct Version {
    checker: Option<Updates>,
}

impl Version {
    pub fn new(w: &App, directory: &std::path::Path, offline: bool) -> Self {
        let supported = cfg!(any(windows, target_os = "linux"));
        w.set_version(env!("CARGO_PKG_VERSION").into());
        w.set_can_check(!offline && supported);
        let state = Self {
            checker: (!offline && supported).then(|| Updates::new(directory)),
        };
        state.refresh(w);
        state
    }
    fn refresh(&self, w: &App) {
        if let Some(updates) = &self.checker {
            w.set_update_ready(updates.available().is_some());
            w.set_checking_version(updates.busy());
            w.set_auto_check(updates.enabled());
            w.set_update_status(updates.summary().into());
            w.set_schedule(updates.schedule().into());
        } else {
            w.set_update_status("Update checks are unavailable in this session.".into());
            w.set_schedule("Last automatic check   —\nNext automatic check   Disabled".into());
        }
    }
    pub fn tick(&mut self, w: &App) {
        if self.checker.as_mut().is_some_and(Updates::tick) {
            self.refresh(w);
        }
    }
}

impl Editor {
    pub(super) fn update_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if cmd == "updates" {
            self.version.refresh(w);
            w.set_capturing(false);
            w.set_listening(false);
            w.set_page("updates".into());
            w.set_hint(
                "Checks only look for PadRelay Next. You choose when to install an update.".into(),
            );
            return Ok(());
        }
        if cmd == "update-steam" {
            if self.shell.offline {
                return Err(
                    "Open Steam Settings and choose Controller to check for firmware.".into(),
                );
            }
            open_link(STEAM_SETTINGS)?;
            w.set_hint("In Steam Settings, choose Controller to check firmware.".into());
            return Ok(());
        }
        let updates = self
            .version
            .checker
            .as_mut()
            .ok_or("Update checks are unavailable in this session.")?;
        match cmd {
            "update-auto" => updates.set_enabled(!updates.enabled())?,
            "update-check" if !updates.busy() => updates.manual(),
            "update-view" if !updates.busy() => {
                let page = updates.url().ok_or("Check for updates first.")?;
                open_link(page)?;
            }
            _ => {}
        }
        self.version.tick(w);
        self.version.refresh(w);
        Ok(())
    }
}

fn valid_page(url: &str) -> bool {
    let Some(tag) =
        url.strip_prefix("https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-")
    else {
        return false;
    };
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    tag.split('.').count() == 3
        && tag
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

fn open_link(url: &str) -> Result<(), String> {
    if url != STEAM_SETTINGS && !valid_page(url) {
        return Err("This release link could not be verified.".into());
    }
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                action: *const u16,
                path: *const u16,
                args: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
        let page: Vec<u16> = url.encode_utf16().chain([0]).collect();
        let open = [111u16, 112, 101, 110, 0];
        let status = unsafe {
            ShellExecuteW(
                0,
                open.as_ptr(),
                page.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if status > 32 {
            return Ok(());
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        if let Ok(mut child) = Command::new("/usr/bin/xdg-open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = std::thread::Builder::new()
                .name("padrelay-browser".into())
                .spawn(move || {
                    let _ = child.wait();
                });
            return Ok(());
        }
    }
    if url == STEAM_SETTINGS {
        return Err("Open Steam Settings and choose Controller to check for firmware.".into());
    }
    Err(format!("Open this release in your browser. {url}"))
}

#[cfg(test)]
mod tests {
    use super::valid_page;
    #[test]
    fn only_canonical_next_tags_can_open_the_browser() {
        let repo = "https://github.com/DeusesPR/PadRelay/releases/tag/";
        for tag in ["padrelay-next-1.0.0", "padrelay-next-v2.13.9"] {
            assert!(valid_page(&format!("{repo}{tag}")));
        }
        for tag in [
            "v2.0.0",
            "padrelay-next-v2.0.0/..",
            "padrelay-next-0.1.",
            "padrelay-next-4.5.6?path=test",
            "padrelay-next-4.5.6#install",
            "padrelay-next-4.5.6\n",
        ] {
            assert!(!valid_page(&format!("{repo}{tag}")));
        }
        assert!(!valid_page("file:///settings"));
    }
}

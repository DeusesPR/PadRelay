//! A check, a package download, and opening setup are separate decisions.
use super::{App, Editor, strings};
use crate::ui::ReleaseInfo;
use padrelay::updates::{Downloaded, Package, Transfer, Updates};
use slint::ComponentHandle;
use std::path::Path;

const STEAM_SETTINGS: &str = "steam://open/settings";
const UNAVAILABLE: &str = "Update checks are unavailable in this session.";
const REVIEW: &str = "Review the new version before downloading it.";

pub(super) struct Version {
    checker: Option<Updates>,
    preferred: Option<String>,
    saved: Option<Downloaded>,
    transfer: Option<Transfer>,
    reviewing: bool,
    problem: String,
}

impl Version {
    pub fn new(w: &App, directory: &Path, offline: bool) -> Self {
        let supported = cfg!(any(windows, target_os = "linux"));
        w.set_version(env!("CARGO_PKG_VERSION").into());
        w.set_can_check(!offline && supported);
        let state = Self {
            checker: (!offline && supported).then(|| Updates::new(directory)),
            preferred: None,
            transfer: None,
            saved: None,
            reviewing: false,
            problem: String::new(),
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
            if w.get_page() == "release" {
                self.render_release(w, updates);
            }
        } else {
            w.set_update_status(UNAVAILABLE.into());
            w.set_schedule("Last automatic check   —\nNext automatic check   Disabled".into());
        }
    }

    fn selected(&self, packages: &[Package]) -> usize {
        self.preferred
            .as_ref()
            .and_then(|name| packages.iter().position(|p| p.name() == name))
            .unwrap_or(0)
    }

    fn current<'a>(&self, updates: &'a Updates) -> Option<&'a Package> {
        let packages = updates.packages();
        packages.get(self.selected(packages))
    }

    fn render_release(&self, w: &App, updates: &Updates) {
        let packages = updates.packages();
        let mut info = ReleaseInfo {
            available: updates.available().unwrap_or_default().into(),
            formats: strings(packages.iter().map(Package::label)),
            selected: self.selected(packages) as i32,
            progress: self.transfer.as_ref().map_or(-1, |t| t.percent() as i32),
            reviewing: self.reviewing,
            problem: self.problem.as_str().into(),
            ..Default::default()
        };
        if let Some(p) = self.current(updates) {
            info.name = p.name().into();
            info.digest = p.sha256().into();
            info.size = format!("{:.1} MiB", p.size_bytes() as f64 / 1_048_576.0).into();
            info.saved = self.saved.as_ref().is_some_and(|f| f.package() == p);
        }
        w.set_release_info(info);
    }

    fn cancel(&mut self) {
        self.transfer = None;
        self.reviewing = false;
        self.problem.clear();
    }

    pub fn choose(&mut self, w: &App, n: usize) {
        if w.get_page() == "release"
            && self.transfer.is_none()
            && let Some(package) = self.checker.as_ref().and_then(|u| u.packages().get(n))
        {
            self.preferred = Some(package.name().to_owned());
            self.problem.clear();
            self.refresh(w);
        }
    }

    fn begin(&mut self, w: &App, open: bool) -> Result<(), String> {
        if w.get_page() != "release" || self.transfer.is_some() {
            return Ok(());
        }
        let updates = self.checker.as_ref().ok_or(UNAVAILABLE)?;
        let package = self
            .current(updates)
            .ok_or("Check again for a verified package.")?;
        self.problem.clear();
        if open {
            let saved = self
                .saved
                .as_ref()
                .filter(|f| f.package() == package)
                .ok_or("Download and verify the package first.")?;
            self.transfer = Some(saved.recheck()?);
            self.reviewing = true;
        } else if let Some(folder) = rfd::FileDialog::new()
            .set_title("Save the verified update in this folder")
            .pick_folder()
        {
            self.transfer = Some(package.download(&folder)?);
            self.reviewing = false;
        }
        self.refresh(w);
        Ok(())
    }

    // Consume the request exactly once. A user leaving Review while a check
    // is pending cannot be surprised by a delayed installer or app exit.
    pub(super) fn tick(&mut self, w: &App, can_open: bool) {
        let mut refresh = false;
        if self.transfer.is_some() && w.get_page() != "release" {
            self.cancel();
        }
        if let Some(transfer) = &self.transfer {
            let Some(result) = transfer.poll() else {
                let percent = transfer.percent() as i32;
                if percent != w.get_release_info().progress {
                    self.refresh(w);
                }
                return;
            };
            refresh = true;
            self.transfer = None;
            let opening = std::mem::take(&mut self.reviewing);
            match result {
                Ok(saved) if !opening => self.saved = Some(saved),
                Ok(saved) => {
                    if can_open && w.window().is_visible() && !w.window().is_minimized() {
                        match saved
                            .checked_path()
                            .ok_or("Verify the package again.")
                            .and_then(open_package)
                        {
                            Ok(()) => {
                                let _ = slint::quit_event_loop();
                                return;
                            }
                            Err(e) => self.problem = e.into(),
                        }
                    } else {
                        self.problem = "Setup was paused. Reopen it when you are ready.".into();
                    }
                }
                Err(e) => {
                    if opening {
                        self.saved = None;
                    }
                    self.problem = e;
                    // Revalidate the badge after a failed download, including
                    // the case where the publisher withdrew this release.
                    if let Some(check) = &mut self.checker {
                        check.manual();
                    }
                }
            }
        }
        if self.checker.as_mut().is_some_and(Updates::tick) || refresh {
            #[cfg(target_os = "linux")]
            if self.preferred.is_none()
                && let Some(check) = &self.checker
                && check.packages().len() > 1
            {
                let suffix = if Path::new("/etc/debian_version").exists() {
                    ".deb"
                } else if Path::new("/usr/bin/rpm").exists() {
                    ".rpm"
                } else {
                    ".tar.gz"
                };
                self.preferred = check
                    .packages()
                    .iter()
                    .find(|p| p.name().ends_with(suffix))
                    .map(|p| p.name().to_owned());
            }
            self.refresh(w);
        }
    }
}

impl Editor {
    pub(super) fn updates_from_tray(&mut self, w: &App, firmware: bool) -> Result<(), String> {
        if firmware
            && !self.shell.offline
            && !super::confirm(
                "Controller and puck firmware",
                "Open Steam Settings to check for firmware updates?\n\nChoose Controller in Steam to see what’s available.",
            )
        {
            return Ok(());
        }
        // Changing pages cancels an active transfer. A second tray click
        // should simply bring that existing download or review forward.
        if w.get_page() == "release" {
            return if firmware {
                self.update_command(w, "update-steam")
            } else {
                Ok(())
            };
        }
        self.update_command(w, "updates")?;
        let action = if firmware {
            "update-steam"
        } else if w.get_update_ready() {
            "update-review"
        } else {
            "update-check"
        };
        self.update_command(w, action)
    }

    pub(super) fn update_command(&mut self, w: &App, cmd: &str) -> Result<(), String> {
        if cmd == "updates" {
            self.version.cancel();
            w.set_capturing(false);
            w.set_listening(false);
            w.set_page("updates".into());
            self.version.refresh(w);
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
        let can_open = self.can_open_update(w);
        let updates = self.version.checker.as_mut().ok_or(UNAVAILABLE)?;
        match cmd {
            "update-auto" => updates.set_enabled(!updates.enabled())?,
            "update-check" if !updates.busy() && self.version.transfer.is_none() => {
                self.version.problem.clear();
                updates.manual();
            }
            "update-review" if !updates.busy() && updates.available().is_some() => {
                w.set_page("release".into());
                w.set_hint(REVIEW.into());
                // On restart only the version is cached. Never enable the
                // download button until a live metadata check succeeds.
                if updates.packages().is_empty() {
                    updates.manual();
                }
            }
            "update-view" if !updates.busy() => {
                let page = updates.url().ok_or("Check for updates first.")?;
                open_link(page)?;
            }
            "update-download" => return self.version.begin(w, false),
            "update-open" if can_open => return self.version.begin(w, true),
            "update-cancel" => self.version.cancel(),
            _ => {}
        }
        self.version.tick(w, can_open);
        self.version.refresh(w);
        Ok(())
    }

    pub(super) fn can_open_update(&self, w: &App) -> bool {
        !self.shell.offline
            && !self.opening
            && !self.book.dirty()
            && !w.get_creating()
            && !w.get_playing()
            && !w.get_ask_resume()
            && w.get_page() == "release"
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

/// Only open built-in destinations. No profile information, attachments
/// or other player-supplied text becomes part of an outgoing URL.
#[derive(Clone, Copy)]
pub(super) enum Community {
    Layouts,
    Share,
    Help,
}

impl Community {
    fn url(self) -> &'static str {
        match self {
            Self::Layouts => {
                "https://github.com/DeusesPR/PadRelay/issues?q=is%3Aissue%20label%3Alayout"
            }
            Self::Share => "https://github.com/DeusesPR/PadRelay/issues/new?template=layout.md",
            Self::Help => "https://github.com/DeusesPR/PadRelay/issues/new?template=controls.md",
        }
    }

    pub fn open(self, offline: bool) {
        if !offline && !open_with_system(std::ffi::OsStr::new(self.url())) {
            rfd::MessageDialog::new()
                .set_title("Open GitHub")
                .set_description(format!("Open this address in a browser.\n\n{}", self.url()))
                .show();
        }
    }
}

pub(super) fn steam_library() -> Result<(), String> {
    open_with_system(std::ffi::OsStr::new("steam://open/games"))
        .then_some(())
        .ok_or_else(|| "Open Steam and choose Games → Add a Non-Steam Game.".into())
}

fn open_link(url: &str) -> Result<(), String> {
    if url != STEAM_SETTINGS && !valid_page(url) {
        return Err("This release link could not be verified.".into());
    }
    if open_with_system(std::ffi::OsStr::new(url)) {
        return Ok(());
    }
    if url == STEAM_SETTINGS {
        return Err("Open Steam Settings and choose Controller to check for firmware.".into());
    }
    Err(format!("Open this release in your browser. {url}"))
}

fn open_package(path: &Path) -> Result<(), &'static str> {
    if path.is_absolute() && open_with_system(path.as_os_str()) {
        return Ok(());
    }
    Err("Your system could not open the package. Open it from the download folder.")
}

fn open_with_system(item: &std::ffi::OsStr) -> bool {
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
        use std::os::windows::ffi::OsStrExt;
        let page: Vec<u16> = item.encode_wide().chain([0]).collect();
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
            return true;
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        if let Ok(mut child) = Command::new("/usr/bin/xdg-open")
            .arg(item)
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
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::{Community, valid_page};
    #[test]
    fn community_links_only_browse_layouts_or_open_blank_forms() {
        let issues = "https://github.com/DeusesPR/PadRelay/issues";
        for (link, path) in [
            (Community::Layouts, "?q=is%3Aissue%20label%3Alayout"),
            (Community::Share, "/new?template=layout.md"),
            (Community::Help, "/new?template=controls.md"),
        ] {
            assert_eq!(link.url().strip_prefix(issues), Some(path));
            assert!(!valid_page(link.url()));
            link.open(true);
        }
        assert!(
            include_str!("../../../.github/ISSUE_TEMPLATE/layout.md").contains("labels: layout")
        );
        assert!(include_str!("../../../.github/ISSUE_TEMPLATE/controls.md").contains("control"));
    }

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

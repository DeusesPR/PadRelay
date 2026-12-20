//! Opt-in update check for PadRelay on Windows and Linux.
//!
//! The editor keeps one [`Updates`] value and calls [`Updates::tick`] from its
//! timer. The constructor only reads `padrelay-next-updates.json` in the
//! directory it is given. A check downloads metadata only. Fetching an
//! installer requires a separate, explicit request.
//!
//! Automatic checks stay off until [`Updates::set_enabled`] is true. While the
//! editor is open they run at most once a day. [`Updates::manual`] always asks
//! for a new check on the next tick, including when automatic checks are off.
//! A failed check leaves the previous notice in place. A successful check that
//! no longer lists that release clears it.
//!
//! Only a non-draft, non-prerelease GitHub release whose tag is exactly
//! `padrelay-next-` plus an optional `v` plus `MAJOR.MINOR.PATCH` can match.
//! Legacy tags are ignored. Windows needs `PadRelay-Next-Setup-x64.exe`.
//! Linux needs `PadRelay-Next-linux-x86_64.deb`, `.rpm` or `.tar.gz`.
//! Include a matching `.sha256` file or combined `SHA256SUMS.txt`. Both
//! assets must use the canonical `https://github.com/DeusesPR/PadRelay`
//! download URL. The list itself is only
//! `https://api.github.com/repos/DeusesPR/PadRelay/releases`.

use semver::Version as Semver;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod package;
mod transport;
pub use package::{Downloaded, Package, Transfer};

#[cfg(test)]
mod tests;

const STORE_NAME: &str = "padrelay-next-updates.json";
const RELEASES: &str = "https://api.github.com/repos/DeusesPR/PadRelay/releases";
const ORIGIN: &str = "https://github.com/DeusesPR/PadRelay";
#[cfg(windows)]
const CURL_WINDOWS: &str = r"C:\Windows\System32\curl.exe";
#[cfg(any(target_os = "linux", test))]
const CURL_LINUX: &str = "/usr/bin/curl";
const DAY: i64 = 86_400;
const SUMS: &str = "SHA256SUMS.txt";
const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_STORE: usize = 65_536;
const MAX_YEAR_SECS: i64 = 253_402_300_799;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ERR_CHECK: &str = "Could not check for updates.";
const ERR_LIST: &str = "Could not read the release list.";
const ERR_SAVE: &str = "Could not save update settings.";

#[cfg(any(windows, test))]
const WINDOWS_FILES: &[&str] = &["PadRelay-Next-Setup-x64.exe"];
#[cfg(any(target_os = "linux", test))]
const LINUX_FILES: &[&str] = &[
    "PadRelay-Next-linux-x86_64.deb",
    "PadRelay-Next-linux-x86_64.rpm",
    "PadRelay-Next-linux-x86_64.tar.gz",
];

const PROXY_KEYS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "CURL_HOME",
];

struct Offer {
    packages: Vec<Package>,
    version: String,
    page: String,
    tag: String,
    notes: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ok: Option<bool>,
}

enum Source {
    #[cfg_attr(not(test), allow(dead_code))]
    Body(Result<Vec<u8>, String>),
    #[cfg_attr(test, allow(dead_code))]
    Network,
    #[cfg_attr(not(test), allow(dead_code))]
    Blocked,
}

/// PadRelay update notice and schedule.
///
/// Call every method from the UI thread. [`Updates::tick`] is the only call
/// that starts work, and it returns without waiting on the network.
pub struct Updates {
    dir: PathBuf,
    enabled: bool,
    last: Option<i64>,
    notice: Option<Offer>,
    /// `Some(true)` after a check that could be read. `Some(false)` after a
    /// failure. `None` before the first completed check.
    ok: Option<bool>,
    busy: bool,
    manual: bool,
    again: bool,
    rx: Option<Receiver<Result<Option<Offer>, String>>>,
    #[cfg(test)]
    feed: Option<Result<Vec<u8>, String>>,
    #[cfg(test)]
    gate: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(test)]
    now: Option<i64>,
    #[cfg(test)]
    spawns: u32,
}

impl Updates {
    /// Read the private sidecar in `config_dir`. Missing or unreadable files
    /// leave automatic checks off. This does not create a file or contact the network.
    pub fn new(config_dir: &std::path::Path) -> Self {
        let dir = config_dir.to_path_buf();
        let store = read_store(&dir.join(STORE_NAME));
        let notice = store.tag.as_deref().and_then(notice_from_tag);
        Self {
            dir,
            enabled: store.enabled,
            last: usable_last(store.last),
            notice,
            ok: store.ok,
            busy: false,
            manual: false,
            again: false,
            rx: None,
            #[cfg(test)]
            feed: None,
            #[cfg(test)]
            gate: None,
            #[cfg(test)]
            now: None,
            #[cfg(test)]
            spawns: 0,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Persist the automatic-check opt-in. `Ok` means the sidecar was written.
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let prev = self.enabled;
        self.enabled = enabled;
        if let Err(err) = self.save() {
            self.enabled = prev;
            return Err(err);
        }
        Ok(())
    }

    /// Ask for a new check. The next [`Updates::tick`] starts it even when
    /// automatic checks are off or the daily interval has not elapsed. A check
    /// that is already running is followed by one more.
    pub fn manual(&mut self) {
        if self.busy {
            self.again = true;
        } else {
            self.manual = true;
        }
    }

    /// Advance the checker without blocking. Returns whether the notice,
    /// summary, schedule, or busy flag changed. At most one worker runs.
    pub fn tick(&mut self) -> bool {
        if host_files().is_none() {
            self.manual = false;
            self.again = false;
            return false;
        }
        let changed = self.poll();
        if self.busy {
            return changed;
        }
        if self.again {
            self.again = false;
            self.manual = true;
        }
        if !self.manual && !self.enabled {
            return changed;
        }
        let now = self.now_secs();
        let auto = self.enabled && due(self.last, now);
        if !self.manual && !auto {
            return changed;
        }
        self.manual = false;
        if auto {
            self.last = Some(now);
            let _ = self.save();
        }
        self.spawn();
        true
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// Newest accepted PadRelay version, if one is still offered.
    pub fn available(&self) -> Option<&str> {
        host_files()?;
        self.notice.as_ref().map(|notice| notice.version.as_str())
    }

    /// GitHub release page for [`Updates::available`]. This is not opened.
    pub fn url(&self) -> Option<&str> {
        host_files()?;
        self.notice.as_ref().map(|notice| notice.page.as_str())
    }

    /// Verified metadata is never restored from disk. A cached notice
    /// needs a fresh check before any package can be downloaded.
    pub fn packages(&self) -> &[Package] {
        if self.busy || self.ok != Some(true) {
            return &[];
        }
        self.notice.as_ref().map_or(&[], |n| n.packages.as_slice())
    }

    /// What changed, from the "New in" section of the checked release's
    /// notes, as plain text. Empty until a live check, like the packages.
    pub fn notes(&self) -> &str {
        if self.packages().is_empty() {
            return "";
        }
        self.notice.as_ref().map_or("", |n| n.notes.as_str())
    }

    pub fn summary(&self) -> String {
        if host_files().is_none() {
            return "Update checks are not available on this system.".to_string();
        }
        if self.busy {
            return "Checking for PadRelay updates.".to_string();
        }
        if let Some(notice) = &self.notice {
            let last = if self.ok == Some(false) {
                " The latest check failed."
            } else {
                ""
            };
            return format!("PadRelay {} is available.{last}", notice.version);
        }
        match self.ok {
            Some(false) => ERR_CHECK.to_string(),
            // A successful search covers published releases for this platform.
            // It cannot compare two manual builds with the same dev version.
            Some(true) => no_new_release(env!("CARGO_PKG_VERSION_PRE")).to_string(),
            None if !self.enabled => "Automatic update checks are off.".to_string(),
            None => "No update check yet.".to_string(),
        }
    }

    /// Last automatic check and the next one, or `disabled` when opted out.
    pub fn schedule(&self) -> String {
        let last = match self.last {
            Some(stamp) => format_unix(stamp),
            None => "never".to_string(),
        };
        let next = if !self.enabled {
            "disabled".to_string()
        } else if due(self.last, self.now_secs()) {
            "due".to_string()
        } else {
            format_unix(self.last.unwrap_or(0).saturating_add(DAY))
        };
        format!("Last automatic check   {last}\nNext automatic check   {next}")
    }

    fn poll(&mut self) -> bool {
        let Some(rx) = self.rx.take() else {
            return false;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                self.rx = Some(rx);
                false
            }
            Err(TryRecvError::Disconnected) => {
                self.busy = false;
                self.finish(Err(ERR_CHECK.to_string()));
                true
            }
            Ok(result) => {
                self.busy = false;
                self.finish(result);
                true
            }
        }
    }

    fn spawn(&mut self) {
        let Some(files) = host_files() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let source = self.take_source();
        let gate = self.take_gate();
        let current = env!("CARGO_PKG_VERSION").to_string();
        match thread::Builder::new()
            .name("padrelay-next-updates".to_string())
            .spawn(move || {
                wait_gate(gate);
                let result = run(source, &current, files);
                let _ = tx.send(result);
            }) {
            Ok(_) => {
                self.rx = Some(rx);
                self.busy = true;
                #[cfg(test)]
                {
                    self.spawns += 1;
                }
            }
            Err(_) => self.finish(Err(ERR_CHECK.to_string())),
        }
    }

    fn finish(&mut self, result: Result<Option<Offer>, String>) {
        match result {
            Ok(Some(offer)) => {
                self.notice = Some(offer);
                self.ok = Some(true);
            }
            Ok(None) => {
                self.notice = None;
                self.ok = Some(true);
            }
            Err(_) => self.ok = Some(false),
        }
        let _ = self.save();
    }

    fn save(&self) -> Result<(), String> {
        let path = self.dir.join(STORE_NAME);
        let store = Store {
            enabled: self.enabled,
            last: self.last,
            tag: self.notice.as_ref().map(|notice| notice.tag.clone()),
            ok: self.ok,
        };
        let mut bytes = serde_json::to_vec_pretty(&store).map_err(|_| ERR_SAVE.to_string())?;
        bytes.push(b'\n');
        let replace = match std::fs::symlink_metadata(&path) {
            Ok(_) => {
                crate::layout::platform::verify_regular_save_target(&path).map_err(|_| ERR_SAVE)?;
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            _ => return Err(ERR_SAVE.to_string()),
        };
        crate::profiles::write_bytes(&path, &bytes, replace).map_err(|_| ERR_SAVE.to_string())
    }

    fn now_secs(&self) -> i64 {
        #[cfg(test)]
        if let Some(now) = self.now {
            return now;
        }
        wall_now()
    }

    fn take_source(&mut self) -> Source {
        #[cfg(test)]
        {
            self.feed
                .take()
                .map(Source::Body)
                .unwrap_or(Source::Blocked)
        }
        #[cfg(not(test))]
        Source::Network
    }

    fn take_gate(&mut self) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        #[cfg(test)]
        {
            self.gate.take()
        }
        #[cfg(not(test))]
        None
    }

    #[cfg(test)]
    fn set_now(&mut self, now: i64) {
        self.now = Some(now);
    }

    #[cfg(test)]
    fn set_feed(&mut self, body: Result<Vec<u8>, String>) {
        self.feed = Some(body);
    }

    #[cfg(test)]
    fn set_gate(&mut self, gate: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.gate = Some(gate);
    }

    #[cfg(test)]
    fn spawns(&self) -> u32 {
        self.spawns
    }
}

fn host_files() -> Option<&'static [&'static str]> {
    #[cfg(windows)]
    {
        Some(WINDOWS_FILES)
    }
    #[cfg(target_os = "linux")]
    {
        Some(LINUX_FILES)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

fn notice_from_tag(tag: &str) -> Option<Offer> {
    let version = parse_next_tag(tag)?;
    let current = parse_running(env!("CARGO_PKG_VERSION"))?;
    if !version.cmp_precedence(&current).is_gt() {
        return None;
    }
    Some(Offer {
        packages: Vec::new(),
        version: version.to_string(),
        page: page_url(tag),
        tag: tag.to_string(),
        notes: String::new(),
    })
}

fn run(source: Source, current: &str, files: &[&str]) -> Result<Option<Offer>, String> {
    let bytes = match source {
        Source::Body(body) => body?,
        Source::Network => transport::feed(&transport::Progress::default())?,
        Source::Blocked => return Err(ERR_CHECK.to_string()),
    };
    if bytes.len() > MAX_BODY {
        return Err(ERR_CHECK.to_string());
    }
    select(&bytes, current, files)
}

fn select(bytes: &[u8], current: &str, files: &[&str]) -> Result<Option<Offer>, String> {
    if bytes.len() > MAX_BODY {
        return Err(ERR_CHECK.to_string());
    }
    let current = parse_running(current).ok_or(ERR_CHECK)?;
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| ERR_LIST.to_string())?;
    let list = value.as_array().ok_or(ERR_LIST)?;
    let mut best: Option<(Semver, Offer)> = None;
    for item in list {
        let Some((version, offer)) = consider(item, &current, files) else {
            continue;
        };
        let newer = match &best {
            None => true,
            Some((have, _)) => version.cmp_precedence(have) == std::cmp::Ordering::Greater,
        };
        if newer {
            best = Some((version, offer));
        }
    }
    Ok(best.map(|(_, offer)| offer))
}

/// The running version's own Windows Setup, to run it again without
/// updating: to add the USB/IP driver or remove PadRelay Legacy, which a
/// quiet update leaves alone. Blocking (one release-list request): call it
/// off the UI thread. The download is checked like an update.
#[cfg(windows)]
pub fn own_setup() -> Result<Package, String> {
    if !env!("CARGO_PKG_VERSION_PRE").is_empty() {
        return Err(format!(
            "Run the PadRelay {} preview installer again to change the driver or remove Legacy.",
            env!("CARGO_PKG_VERSION")
        ));
    }
    let current = env!("CARGO_PKG_VERSION");
    let list = transport::feed(&transport::Progress::default())?;
    own_release(&list, current, WINDOWS_FILES[0])?.ok_or_else(|| {
        format!(
            "PadRelay {current} Setup is not published on GitHub. Download PadRelay Setup from the website and run it."
        )
    })
}

/// The published package `file` of exactly the running stable version.
/// A preview or local build has no release of its own.
#[cfg(any(windows, test))]
fn own_release(bytes: &[u8], current: &str, file: &str) -> Result<Option<Package>, String> {
    if bytes.len() > MAX_BODY {
        return Err(ERR_CHECK.to_string());
    }
    let Some(current) = parse_stable(current.trim()) else {
        return Ok(None);
    };
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| ERR_LIST.to_string())?;
    let list = value.as_array().ok_or(ERR_LIST)?;
    for item in list {
        let Some(tag) = published_tag(item) else {
            continue;
        };
        if !parse_next_tag(tag).is_some_and(|v| v.cmp_precedence(&current).is_eq()) {
            continue;
        }
        let Some(assets) = item.get("assets").and_then(|a| a.as_array()) else {
            continue;
        };
        if packaged(assets, tag, &[file])
            && let Some(package) = Package::parse(assets, tag, file)
        {
            return Ok(Some(package.own()));
        }
    }
    Ok(None)
}

/// The tag of a published (non-draft, non-prerelease) release.
fn published_tag(item: &serde_json::Value) -> Option<&str> {
    // Missing or non-false flags are not a published release.
    if item.get("draft").and_then(|value| value.as_bool()) != Some(false) {
        return None;
    }
    if item.get("prerelease").and_then(|value| value.as_bool()) != Some(false) {
        return None;
    }
    item.get("tag_name")?.as_str()
}

fn consider(item: &serde_json::Value, current: &Semver, files: &[&str]) -> Option<(Semver, Offer)> {
    let tag = published_tag(item)?;
    let version = parse_next_tag(tag)?;
    if !version.cmp_precedence(current).is_gt() {
        return None;
    }
    let assets = item.get("assets")?.as_array()?;
    if files.is_empty() || !packaged(assets, tag, files) {
        return None;
    }
    let offer = Offer {
        packages: files
            .iter()
            .filter_map(|name| Package::parse(assets, tag, name))
            .collect(),
        version: version.to_string(),
        page: page_url(tag),
        tag: tag.to_string(),
        notes: item
            .get("body")
            .and_then(|value| value.as_str())
            .map(release_notes)
            .unwrap_or_default(),
    };
    Some((version, offer))
}

fn packaged(assets: &[serde_json::Value], tag: &str, files: &[&str]) -> bool {
    files.iter().any(|file| {
        let hash = format!("{file}.sha256");
        has_file(assets, tag, file) && (has_file(assets, tag, &hash) || has_file(assets, tag, SUMS))
    })
}

fn has_file(assets: &[serde_json::Value], tag: &str, name: &str) -> bool {
    assets.iter().any(|asset| asset_ok(asset, tag, name))
}

fn asset_ok(asset: &serde_json::Value, tag: &str, name: &str) -> bool {
    if asset.get("name").and_then(|value| value.as_str()) != Some(name) {
        return false;
    }
    if let Some(state) = asset.get("state")
        && !state.is_null()
        && state.as_str() != Some("uploaded")
    {
        return false;
    }
    let url = asset
        .get("browser_download_url")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    url == download_url(tag, name)
}

const MAX_NOTES: usize = 1_500;

/// The "## New in …" section of a release body as plain text: headings and
/// bullets kept, Markdown emphasis, code marks, tables and link targets
/// dropped. Other sections (downloads, guides) stay on the release page.
fn release_notes(body: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in body.lines() {
        let line = line.trim_end();
        if let Some(heading) = line.strip_prefix("## ") {
            if inside {
                break;
            }
            inside = heading.trim_start().starts_with("New in");
            continue;
        }
        if !inside || line.trim_start().starts_with('|') {
            continue;
        }
        let text = line.trim_start_matches('#').trim();
        let bullet = text.strip_prefix("- ").or_else(|| text.strip_prefix("* "));
        let mut plain = String::new();
        if bullet.is_some() {
            plain.push_str("•  ");
        }
        plain_inline(bullet.unwrap_or(text), &mut plain);
        if plain.is_empty() && out.ends_with("\n\n") {
            continue;
        }
        out.push_str(&plain);
        out.push('\n');
        if out.chars().count() > MAX_NOTES {
            let mut cut: String = out.chars().take(MAX_NOTES).collect();
            if let Some(space) = cut.rfind(' ') {
                cut.truncate(space);
            }
            cut.push_str(" …");
            return cut;
        }
    }
    out.trim().to_string()
}

/// Drop `**`, `__` and backticks, keep link text without its target, and
/// leave out control characters.
fn plain_inline(text: &str, out: &mut String) {
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("**") || rest.starts_with("__") {
            rest = &rest[2..];
        } else if c == '`' {
            rest = &rest[1..];
        } else if c == '['
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close..].find(')')
        {
            plain_inline(&rest[1..close], out);
            rest = &rest[close + end + 1..];
        } else {
            if !c.is_control() {
                out.push(c);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
}

fn page_url(tag: &str) -> String {
    format!("{ORIGIN}/releases/tag/{tag}")
}

fn download_url(tag: &str, file: &str) -> String {
    format!("{ORIGIN}/releases/download/{tag}/{file}")
}

fn due(last: Option<i64>, now: i64) -> bool {
    match last {
        None => true,
        Some(last) => now < last || now.saturating_sub(last) >= DAY,
    }
}

fn usable_last(last: Option<i64>) -> Option<i64> {
    last.filter(|stamp| (0..=MAX_YEAR_SECS).contains(stamp))
}

fn wall_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(MAX_YEAR_SECS))
        .unwrap_or(0)
}

fn format_unix(secs: i64) -> String {
    if !(0..=MAX_YEAR_SECS).contains(&secs) {
        return "unknown".to_string();
    }
    let days = secs.div_euclid(DAY);
    let tod = secs.rem_euclid(DAY) as u32;
    let hour = tod / 3600;
    let minute = (tod % 3600) / 60;
    let (year, month, day) = civil_ymd(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Howard Hinnant's `civil_from_days` for a non-negative Unix day count.
fn civil_ymd(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    (year as i32, month as u32, day as u32)
}

fn no_new_release(prerelease: &str) -> &'static str {
    if prerelease.is_empty() {
        "No newer stable release found on GitHub."
    } else {
        "No newer stable release found on GitHub. Install preview builds manually."
    }
}

fn parse_next_tag(tag: &str) -> Option<Semver> {
    let rest = tag.strip_prefix("padrelay-next-")?;
    let rest = match rest.strip_prefix('v') {
        Some(tail) if tail.starts_with(|c: char| c.is_ascii_digit()) => tail,
        Some(_) => return None,
        None => rest,
    };
    parse_stable(rest)
}

fn parse_running(raw: &str) -> Option<Semver> {
    let version = raw.trim();
    Semver::parse(version.strip_prefix('v').unwrap_or(version)).ok()
}

fn parse_stable(text: &str) -> Option<Semver> {
    let version = Semver::parse(text).ok()?;
    (version.pre.is_empty() && version.build.is_empty()).then_some(version)
}

fn user_agent(version: &str) -> String {
    let cleaned: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
        .collect();
    if cleaned.is_empty() {
        "PadRelay-Next/dev".to_string()
    } else {
        format!("PadRelay-Next/{cleaned}")
    }
}

fn curl_program() -> Option<&'static str> {
    #[cfg(windows)]
    {
        Some(CURL_WINDOWS)
    }
    #[cfg(target_os = "linux")]
    {
        Some(CURL_LINUX)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

fn hide(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn wait_gate(gate: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) {
    let Some(gate) = gate else {
        return;
    };
    while !gate.load(std::sync::atomic::Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(5));
    }
}

fn read_store(path: &Path) -> Store {
    let Ok(file) = crate::layout::platform::open_regular_read(path) else {
        return Store::default();
    };
    let mut buf = Vec::new();
    if file
        .take(MAX_STORE as u64 + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() > MAX_STORE
    {
        return Store::default();
    }
    serde_json::from_slice(&buf).unwrap_or_default()
}

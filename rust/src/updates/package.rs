//! Explicit user downloads. A persisted notice, URL, or file path can never
//! authorize a download. Check the live release before every download and
//! again before offering the saved file to the system package handler.
#[cfg(any(windows, test))]
use super::own_release;
use super::transport::{Fetch, Progress, feed};
use super::{asset_ok, download_url, host_files, select};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    mpsc::{self, Receiver, TryRecvError},
};

const MAX_PACKAGE: u64 = 256 * 1024 * 1024;
const MAX_CHECKSUM: u64 = 1024;
const MISMATCH: &str = "The package failed verification. Check again before downloading.";
const CHANGED: &str = "This release changed or was removed. Check for updates again.";
const EXISTS: &str =
    "An update file with this name already exists in the staging folder. Check again to retry.";
const SAVE: &str = "Could not save the update to a writable local folder.";
const READ: &str = "The saved package is unavailable. Download a new copy.";
const FAILED: &str = "Could not finish the update check. Please try again.";

#[derive(Clone, Debug, Eq, PartialEq)]
struct Asset {
    name: String,
    bytes: u64,
    sha256: String,
}

impl Asset {
    fn parse(assets: &[Value], tag: &str, name: &str, max: u64) -> Option<Self> {
        let mut matching = assets
            .iter()
            .filter(|a| a.get("name").and_then(Value::as_str) == Some(name));
        let item = matching.next()?;
        if matching.next().is_some()
            || !asset_ok(item, tag, name)
            || item.get("state")?.as_str()? != "uploaded"
        {
            return None;
        }
        let bytes = item.get("size")?.as_u64()?;
        let digest = item.get("digest")?.as_str()?.strip_prefix("sha256:")?;
        if !(1..=max).contains(&bytes)
            || digest.len() != 64
            || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        Some(Self {
            name: name.into(),
            bytes,
            sha256: digest.to_ascii_lowercase(),
        })
    }

    fn verify(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        progress: &Progress,
    ) -> Result<(), String> {
        let mut buf = [0u8; 65536];
        let mut hash = Sha256::new();
        let mut total = 0;
        loop {
            let n = input.read(&mut buf).map_err(|_| MISMATCH)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > self.bytes {
                return Err(MISMATCH.into());
            }
            progress.mark(total)?;
            hash.update(&buf[..n]);
            output.write_all(&buf[..n]).map_err(|_| SAVE)?;
        }
        if total != self.bytes || format!("{:x}", hash.finalize()) != self.sha256 {
            return Err(MISMATCH.into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Package {
    tag: String,
    installer: Asset,
    checksum: Asset,
    /// The running version's own Setup (see `own_setup`), not an update.
    own: bool,
}

impl Package {
    pub(super) fn parse(assets: &[Value], tag: &str, name: &str) -> Option<Self> {
        let one_file = format!("{name}.sha256");
        let checksum = if assets.iter().any(|a| a["name"] == one_file) {
            Asset::parse(assets, tag, &one_file, MAX_CHECKSUM)?
        } else {
            Asset::parse(assets, tag, super::SUMS, 16 * 1024)?
        };
        Some(Self {
            tag: tag.to_owned(),
            installer: Asset::parse(assets, tag, name, MAX_PACKAGE)?,
            checksum,
            own: false,
        })
    }
    #[cfg(any(windows, test))]
    pub(super) fn own(self) -> Self {
        Self { own: true, ..self }
    }
    pub fn name(&self) -> &str {
        &self.installer.name
    }
    pub fn sha256(&self) -> &str {
        &self.installer.sha256
    }
    pub fn size_bytes(&self) -> u64 {
        self.installer.bytes
    }
    pub fn label(&self) -> &'static str {
        if self.name().ends_with(".exe") {
            "Windows setup"
        } else if self.name().ends_with(".deb") {
            "Debian / Ubuntu"
        } else if self.name().ends_with(".rpm") {
            "Fedora / openSUSE"
        } else {
            "Portable archive"
        }
    }
    pub fn download(&self, folder: &Path) -> Result<Transfer, String> {
        Transfer::start(self.clone(), Action::Download(folder.to_owned()))
    }

    fn refresh(&self, network: &dyn Fetch) -> Result<(), String> {
        let list = feed(network)?;
        let version = env!("CARGO_PKG_VERSION");
        #[cfg(any(windows, test))]
        if self.own {
            return match own_release(&list, version, self.name())? {
                Some(own) if own == *self => Ok(()),
                _ => Err(CHANGED.into()),
            };
        }
        let current = select(&list, version, host_files().ok_or(FAILED)?)?;
        if self.own || !current.is_some_and(|o| o.packages.contains(self)) {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn check_sidecar(&self, network: &dyn Fetch, progress: &Progress) -> Result<(), String> {
        let url = download_url(&self.tag, &self.checksum.name);
        let mut data = Vec::new();
        network.fetch(&url, self.checksum.bytes, &mut |input| {
            self.checksum.verify(input, &mut data, progress)
        })?;
        let text = std::str::from_utf8(&data)
            .map_err(|_| MISMATCH)?
            .trim_end_matches(['\r', '\n']);
        let mut matched = false;
        let combined = self.checksum.name == super::SUMS;
        for line in text.lines() {
            let mut fields = line.split_ascii_whitespace();
            let digest = fields.next().ok_or(MISMATCH)?;
            let file = fields.next().ok_or(MISMATCH)?;
            let file = file.strip_prefix('*').unwrap_or(file);
            if fields.next().is_some()
                || digest.len() != 64
                || !digest.bytes().all(|b| b.is_ascii_hexdigit())
                || file.is_empty()
                || file.contains(['/', '\\'])
            {
                return Err(MISMATCH.into());
            }
            if file == self.name() {
                if matched || !digest.eq_ignore_ascii_case(self.sha256()) {
                    return Err(MISMATCH.into());
                }
                matched = true;
            } else if !combined || file.eq_ignore_ascii_case(self.name()) {
                return Err(MISMATCH.into());
            }
        }
        if !matched {
            return Err(MISMATCH.into());
        }
        Ok(())
    }

    fn save(
        &self,
        network: &dyn Fetch,
        folder: &Path,
        progress: &Progress,
    ) -> Result<Downloaded, String> {
        let dir = destination(folder)?;
        let path = dir.join(self.name());
        if path.try_exists().map_err(|_| SAVE)? {
            return Err(EXISTS.into());
        }
        self.refresh(network)?;
        self.check_sidecar(network, progress)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|_| SAVE)?;
        let url = download_url(&self.tag, self.name());
        network.fetch(&url, self.size_bytes(), &mut |input| {
            self.installer.verify(input, tmp.as_file_mut(), progress)
        })?;
        tmp.as_file().sync_all().map_err(|_| SAVE)?;
        progress.mark(self.size_bytes())?;
        #[cfg(windows)]
        mark_download(tmp.path(), &url)?;
        tmp.persist_noclobber(&path).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                EXISTS
            } else {
                SAVE
            }
        })?;
        Ok(Downloaded {
            path,
            package: self.clone(),
            guard: None,
        })
    }

    fn review(
        &self,
        network: &dyn Fetch,
        path: PathBuf,
        progress: &Progress,
    ) -> Result<Downloaded, String> {
        self.refresh(network)?;
        if destination(path.parent().ok_or(READ)?)?.join(self.name()) != path {
            return Err(READ.into());
        }
        let mut guard = guarded_file(&path)?;
        self.installer
            .verify(&mut guard, &mut std::io::sink(), progress)?;
        Ok(Downloaded {
            path,
            package: self.clone(),
            guard: Some(guard),
        })
    }
}

fn destination(folder: &Path) -> Result<PathBuf, String> {
    if !folder.is_absolute() || !folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(SAVE.into());
    }
    let dir = folder.canonicalize().map_err(|_| SAVE)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::path::{Component, Prefix};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        // Reject network shares and device paths, including mapped drives.
        let Some(Component::Prefix(prefix)) = dir.components().next() else {
            return Err(SAVE.into());
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return Err(SAVE.into());
        };
        let root = [letter as u16, 58, 92, 0];
        if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
            return Err("Updates must be saved on a local fixed drive.".into());
        }
        let source = dir.as_os_str().encode_wide().collect::<Vec<_>>();
        if source.starts_with(&[92, 92, 63, 92]) {
            use std::os::windows::ffi::OsStringExt;
            return Ok(std::ffi::OsString::from_wide(&source[4..]).into());
        }
    }
    Ok(dir)
}

// Preserve the OS's normal checks for an Internet download.
#[cfg(windows)]
fn mark_download(file: &Path, url: &str) -> Result<(), String> {
    let mut zone = file.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    std::fs::write(
        zone,
        format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={url}\r\n"),
    )
    .map_err(|_| "Updates on Windows require a local NTFS drive.".into())
}

fn guarded_file(path: &Path) -> Result<File, String> {
    // No symlinks, reparse points, device paths or hard links. On Windows
    // keep the file locked against writes and rename through ShellExecute.
    #[cfg(windows)]
    let _lock = {
        use std::os::windows::fs::OpenOptionsExt;
        File::options()
            .read(true)
            .share_mode(1)
            .custom_flags(0x0020_0000)
            .open(path)
            .map_err(|_| READ)?
    };
    let _checked = crate::layout::platform::open_regular_read(path).map_err(|_| READ)?;
    #[cfg(windows)]
    return Ok(_lock);
    #[cfg(not(windows))]
    Ok(_checked)
}

/// A saved file that matches a particular set of release assets. Saving
/// never opens the package. Recheck before handing it to a desktop program.
pub struct Downloaded {
    package: Package,
    path: PathBuf,
    guard: Option<File>,
}

impl Downloaded {
    pub fn package(&self) -> &Package {
        &self.package
    }
    pub fn recheck(&self) -> Result<Transfer, String> {
        Transfer::start(self.package.clone(), Action::Review(self.path.clone()))
    }
    pub fn checked_path(&self) -> Option<&Path> {
        self.guard.as_ref().map(|_| self.path.as_path())
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}

enum Action {
    Download(PathBuf),
    Review(PathBuf),
}

/// At most one transfer runs for a user action. Dropping it cancels curl
/// and drops uncommitted temporary files without blocking the event loop.
pub struct Transfer {
    progress: Arc<Progress>,
    size: u64,
    response: Receiver<Result<Downloaded, String>>,
}

impl Transfer {
    fn start(package: Package, action: Action) -> Result<Self, String> {
        let (tx, response) = mpsc::channel();
        let progress = Arc::<Progress>::default();
        let worker = progress.clone();
        let size = package.size_bytes();
        std::thread::Builder::new()
            .name("padrelay-package".into())
            .spawn(move || {
                let result = match action {
                    Action::Download(folder) => package.save(&*worker, &folder, &worker),
                    Action::Review(path) => package.review(&*worker, path, &worker),
                };
                let _ = tx.send(result);
            })
            .map_err(|_| FAILED)?;
        Ok(Self {
            progress,
            size,
            response,
        })
    }

    pub fn percent(&self) -> u8 {
        (100 * self.progress.bytes() / self.size).min(99) as u8
    }

    pub fn poll(&self) -> Option<Result<Downloaded, String>> {
        match self.response.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(FAILED.into())),
        }
    }
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;

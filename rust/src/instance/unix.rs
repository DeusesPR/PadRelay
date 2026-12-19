use std::{
    fs::{self, File, Permissions},
    io,
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::UnixDatagram,
    },
    path::{Path, PathBuf},
};

pub struct Instance {
    // Remove the socket before releasing the lock.
    wake: Option<Wake>,
    _lock: File,
}

struct Wake {
    socket: UnixDatagram,
    path: PathBuf,
    inode: u64,
}

fn owned_socket(path: &Path) -> Option<fs::Metadata> {
    let meta = fs::symlink_metadata(path).ok()?;
    // SAFETY: geteuid has no arguments or side effects.
    (meta.file_type().is_socket() && meta.uid() == unsafe { libc::geteuid() }).then_some(meta)
}

impl Wake {
    fn bind(path: PathBuf) -> io::Result<Self> {
        if owned_socket(&path).is_some() {
            // A previous process did not close cleanly. The lock is ours.
            fs::remove_file(&path)?;
        }
        let socket = with_socket_path(&path, |name| UnixDatagram::bind(name))?;
        fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        socket.set_nonblocking(true)?;
        let inode = fs::symlink_metadata(&path)?.ino();
        Ok(Self {
            socket,
            path,
            inode,
        })
    }

    fn send(path: &Path) -> io::Result<()> {
        let socket = UnixDatagram::unbound()?;
        socket.set_nonblocking(true)?;
        with_socket_path(path, |name| {
            super::while_starting(|| {
                owned_socket(name).is_some_and(|m| m.mode() & 0o077 == 0)
                    && matches!(socket.send_to(b"E", name), Ok(1))
            })
        })
    }
}

// Linux limits a Unix socket address to 107 bytes. Proton prefixes and
// nested XDG config directories can be longer. Refer to the same protected
// directory through a live descriptor for the duration of bind/send.
fn with_socket_path<T>(path: &Path, action: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    #[cfg(target_os = "linux")]
    if path.as_os_str().len() >= 108
        && let (Some(parent), Some(name)) = (path.parent(), path.file_name())
    {
        use std::os::fd::AsRawFd;
        let dir = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_PATH)
            .open(parent)?;
        let short = Path::new("/proc/self/fd")
            .join(dir.as_raw_fd().to_string())
            .join(name);
        return action(&short);
    }
    action(path)
}

impl Drop for Wake {
    fn drop(&mut self) {
        if owned_socket(&self.path).is_some_and(|m| m.ino() == self.inode) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Linux updates through packages, never by Setup reopening PadRelay, so
/// `_after_update` changes nothing here.
pub fn acquire(offline: bool, activate: bool, _after_update: bool) -> io::Result<Option<Instance>> {
    let dir = crate::profiles::root().map_err(io::Error::other)?;
    claim(&dir, offline, activate)
}

fn claim(dir: &Path, offline: bool, activate: bool) -> io::Result<Option<Instance>> {
    fs::create_dir_all(dir)?;
    let mode = if offline { "offline" } else { "editor" };
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(format!("{mode}.lock")))?;
    let meta = lock.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(io::Error::other("Invalid editor lock file."));
    }
    let path = dir.join(format!(".{mode}.sock"));
    match lock.try_lock() {
        Ok(()) => Ok(Some(Instance {
            // Some shared filesystems lack Unix sockets or exceed sun_path.
            // The lock still protects the device and the editor still works.
            wake: Wake::bind(path).ok(),
            _lock: lock,
        })),
        Err(fs::TryLockError::WouldBlock) => {
            if activate {
                Wake::send(&path)?;
            }
            Ok(None)
        }
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

impl Instance {
    /// Only the Windows installer asks a running editor to quit.
    pub fn quit_requested(&self) -> bool {
        false
    }

    pub fn requested(&self) -> bool {
        let Some(wake) = &self.wake else { return false };
        let mut pending = false;
        let mut buf = [0; 2];
        for _ in 0..16 {
            match wake.socket.recv(&mut buf) {
                Ok(1) if buf[0] == b'E' => pending = true,
                Ok(_) => continue,
                Err(_) => break,
            }
        }
        pending
    }
}

#[test]
fn two_launches_share_a_session_but_offline_is_separate() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let first = claim(dir, false, true).unwrap().unwrap();
    let test = claim(dir, true, true).unwrap().unwrap();
    assert!(claim(dir, false, false).unwrap().is_none());
    assert!(!first.requested());
    for _ in 0..3 {
        assert!(claim(dir, false, true).unwrap().is_none());
    }
    assert!(first.requested());
    assert!(!first.requested());
    assert!(!test.requested());
    drop(first);
    assert!(!dir.join(".editor.sock").exists());
    let stale = UnixDatagram::bind(dir.join(".editor.sock")).unwrap();
    drop(stale);
    let again = claim(dir, false, true).unwrap().unwrap();
    assert!(claim(dir, false, true).unwrap().is_none());
    assert!(again.requested());
}

#[test]
#[cfg(target_os = "linux")]
fn nested_configuration_still_wakes_the_original_window() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("very-long-prefix-".repeat(9));
    let original = claim(&dir, false, true).unwrap().unwrap();
    assert!(claim(&dir, false, false).unwrap().is_none());
    assert!(!original.requested());
    assert!(claim(&dir, false, true).unwrap().is_none());
    assert!(original.requested());
    drop(original);
    assert!(!dir.join(".editor.sock").exists());
}

#[test]
fn lock_and_wake_paths_never_overwrite_user_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let keep = dir.join(".editor.sock");
    fs::write(&keep, b"mine").unwrap();
    let first = claim(dir, false, true).unwrap().unwrap();
    assert!(!first.requested());
    drop(first);
    assert_eq!(fs::read(&keep).unwrap(), b"mine");
    std::os::unix::fs::symlink(&keep, dir.join("offline.lock")).unwrap();
    assert!(claim(dir, true, true).is_err());
}

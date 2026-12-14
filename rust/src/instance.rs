//! One editor owns controller access. The relay is its child and exits on pipe EOF.
#[cfg(windows)]
pub fn acquire(offline: bool) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            attributes: *const std::ffi::c_void,
            owned: i32,
            name: *const u16,
        ) -> RawHandle;
        fn GetLastError() -> u32;
    }
    // Share the stable Windows installer's exclusion lock so the two editors
    // cannot both drive the same controller.
    let name: Vec<_> = if offline {
        r"Local\PadRelay.Next.Offline"
    } else {
        r"Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C"
    }
    .encode_utf16()
    .chain([0])
    .collect();
    // SAFETY: name is NUL-terminated, no security descriptor or ownership requested.
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let code = unsafe { GetLastError() };
    if h.is_null() {
        return Err(std::io::Error::from_raw_os_error(code as i32));
    }
    // SAFETY: CreateMutexW returned an owned non-null handle.
    let lock = unsafe { OwnedHandle::from_raw_handle(h) };
    if code == 183 {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    Ok(lock)
}
#[cfg(not(windows))]
pub fn acquire(offline: bool) -> std::io::Result<std::fs::File> {
    let dir = padrelay::profiles::root().map_err(std::io::Error::other)?;
    std::fs::create_dir_all(&dir)?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(if offline {
            "offline.lock"
        } else {
            "editor.lock"
        }))?;
    lock.try_lock()?;
    Ok(lock)
}

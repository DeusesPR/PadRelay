//! Optional private export in the bundled SDL. It changes only the sharing
//! mode of the existing Triton reader under SDL's joystick lock. No new
//! system driver, persistent hide list or changes to Steam are necessary.
use super::{Access, Protection};
use std::ffi::{CStr, CString, c_char, c_int};

type Reserve = unsafe extern "C" fn(*const c_char, u16, c_int) -> c_int;

pub(in crate::input) struct Lease {
    path: CString,
    product: u16,
    reserve: Reserve,
}

impl Lease {
    pub(super) fn open(
        lib: &libloading::Library,
        path: &CStr,
        product: u16,
        _: u64,
    ) -> Result<Self, Protection> {
        // SAFETY: the private ABI lives in triton-access.patch. The guard
        // belongs to Input and is destroyed before the library is unloaded.
        let reserve: Reserve = unsafe { super::super::load_symbol(lib, b"PadRelay_SetReadLock\0") }
            .map_err(|_| Protection::Unavailable)?;
        Self::reserve(path, product, reserve)
    }

    fn reserve(path: &CStr, product: u16, reserve: Reserve) -> Result<Self, Protection> {
        if path.is_empty() || !super::super::is_steam_controller(0x28de, product) {
            return Err(Protection::Unavailable);
        }
        let path = path.to_owned();
        // SAFETY: valid, owned NUL-terminated path, verified by SDL against
        // the exact open physical joystick before it changes its reader.
        match unsafe { reserve(path.as_ptr(), product, 1) } {
            1 => Ok(Self {
                path,
                product,
                reserve,
            }),
            0 => Err(Protection::Busy),
            _ => Err(Protection::Unavailable),
        }
    }
}

impl Access for Lease {
    const RETRY: bool = false;
    fn poll(&mut self, _: u64) -> Protection {
        Protection::Active
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // SAFETY: as above. A detached device is already released by SDL.
        unsafe {
            (self.reserve)(self.path.as_ptr(), self.product, 0);
        }
    }
}

#[test]
fn only_release_a_successful_reservation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn lock(_: *const c_char, product: u16, enabled: c_int) -> c_int {
        if enabled == 0 {
            RELEASED.fetch_add(1, Ordering::Relaxed);
        }
        match product {
            0x1302 => 1,
            0x1303 => 0,
            _ => -1,
        }
    }
    let take = |product| Lease::reserve(c"physical pad", product, lock);
    assert!(matches!(take(0x028e), Err(Protection::Unavailable)));
    assert!(matches!(take(0x1303), Err(Protection::Busy)));
    assert!(matches!(take(0x1304), Err(Protection::Unavailable)));
    assert_eq!(RELEASED.load(Ordering::Relaxed), 0);
    drop(take(0x1302).unwrap());
    assert_eq!(RELEASED.load(Ordering::Relaxed), 1);
}

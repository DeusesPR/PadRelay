//! Full SDL event pump + reader + stock mapper, without any OS devices.
//! Run via qa/virtual_input.py. The script builds a virtual-only SDL library.
use super::*;
use crate::{layout::Layout, runtime::Mapper};
use std::{hint::black_box, time::Instant};

// SDL_VirtualJoystickDesc from the project's pinned SDL_joystick.h.
#[repr(C)]
struct Descriptor {
    version: u32,
    kind: u16,
    pad: u16,
    vendor: u16,
    product: u16,
    axes: u16,
    buttons: u16,
    balls: u16,
    hats: u16,
    pads: u16,
    sensors: u16,
    reserved: [u16; 2],
    button_mask: u32,
    axis_mask: u32,
    name: *const c_char,
    touchpads: *const [u16; 4],
    // Sensor table, user data and eight optional function pointers, all NULL.
    unused: [*const c_void; 10],
}
const _: () = assert!(
    size_of::<Descriptor>()
        == if cfg!(target_pointer_width = "64") {
            136
        } else {
            84
        }
);

struct Driver {
    attach: unsafe extern "C" fn(*const Descriptor) -> u32,
    open: unsafe extern "C" fn(u32) -> *mut c_void,
    set_axis: unsafe extern "C" fn(*mut c_void, c_int, i16) -> bool,
    set_button: unsafe extern "C" fn(*mut c_void, c_int, bool) -> bool,
    close: unsafe extern "C" fn(*mut c_void),
    _lib: Library,
}

impl Driver {
    fn load(path: &Path) -> Self {
        // SAFETY: the harness supplies the pinned SDL3 library matching these
        // declarations. Verify the driver marker before initializing SDL.
        unsafe {
            let lib = Library::new(path).unwrap();
            let revision: unsafe extern "C" fn() -> *const c_char =
                load_symbol(&lib, b"SDL_GetRevision\0").unwrap();
            assert_eq!(CStr::from_ptr(revision()), c"PadRelay-Virtual-Only");
            Self {
                attach: load_symbol(&lib, b"SDL_AttachVirtualJoystick\0").unwrap(),
                open: load_symbol(&lib, b"SDL_OpenJoystick\0").unwrap(),
                set_axis: load_symbol(&lib, b"SDL_SetJoystickVirtualAxis\0").unwrap(),
                set_button: load_symbol(&lib, b"SDL_SetJoystickVirtualButton\0").unwrap(),
                close: load_symbol(&lib, b"SDL_CloseJoystick\0").unwrap(),
                _lib: lib,
            }
        }
    }
    fn add(&self) -> *mut c_void {
        let pads = [[1, 0, 0, 0]; 2];
        let desc = Descriptor {
            version: size_of::<Descriptor>() as u32,
            kind: 1,
            pad: 0,
            vendor: VALVE_VENDOR_ID,
            product: TRITON_PRODUCT_WIRED,
            axes: 6,
            buttons: 22,
            balls: 0,
            hats: 0,
            pads: 2,
            sensors: 0,
            reserved: [0; 2],
            button_mask: (1 << 22) - 1,
            axis_mask: (1 << 6) - 1,
            name: c"Virtual timing test".as_ptr(),
            touchpads: pads.as_ptr(),
            unused: [ptr::null(); 10],
        };
        // SAFETY: SDL copies both the descriptor and the touchpad table here.
        unsafe {
            let id = (self.attach)(&desc);
            assert_ne!(id, 0);
            let handle = (self.open)(id);
            assert!(!handle.is_null());
            handle
        }
    }
}

// Only the virtual joystick table compiled by qa/virtual_input.py is
// accepted. The feeder can update virtual joysticks from a separate thread
// while the calling thread pumps events, exactly as it does during play.
#[cfg(any(target_os = "linux", all(windows, not(feature = "legacy-bridge"))))]
pub(crate) fn with_controllers(
    players: usize,
    run: impl FnOnce(&mut Input, &(dyn Fn(bool, i16) + Sync)),
) {
    let path = std::env::var_os("PADRELAY_VIRTUAL_SDL").unwrap();
    let path = Path::new(&path);
    let driver = Driver::load(path);
    let mut input = Input::open_idle(path, Source::Direct, MAX_SLOTS).unwrap();
    assert!(input.poll().iter().all(Option::is_none));
    let handles: Vec<_> = (0..players).map(|_| driver.add() as usize).collect();
    assert_eq!(input.poll().iter().flatten().count(), players);
    // SAFETY: SDL_UpdateJoysticks has no parameters and no return value.
    let update: unsafe extern "C" fn() =
        unsafe { load_symbol(&driver._lib, b"SDL_UpdateJoysticks\0").unwrap() };
    run(&mut input, &|held, stick| {
        // SAFETY: these SDL calls support any thread. The borrowed closure
        // cannot escape run(), so all handles, SDL and the DLL remain live.
        unsafe {
            for &address in &handles {
                let pad = address as *mut c_void;
                assert!((driver.set_axis)(pad, 0, stick));
                assert!((driver.set_button)(pad, 0, held));
            }
            // Publish even when the next poll is late: two short taps must
            // become two distinct events, not one overwritten pending state.
            update();
        }
    });
    for address in handles {
        // SAFETY: drop the fixture references before SDL shuts down.
        unsafe { (driver.close)(address as *mut c_void) };
    }
}

#[test]
#[ignore = "requires qa/virtual_input.py and a virtual-only SDL"]
fn reader_cost() {
    let path = std::env::var_os("PADRELAY_VIRTUAL_SDL").unwrap();
    let path = Path::new(&path);
    let driver = Driver::load(path);
    let mut input = Input::open_idle(path, Source::Direct, MAX_SLOTS).unwrap();
    assert!(input.poll().iter().all(Option::is_none));
    let mut handles = Vec::new();
    let mut mappers: [Mapper; MAX_SLOTS] =
        std::array::from_fn(|_| Mapper::from_layout(&Layout::default()));
    let sampling = mappers.each_ref().map(|m| m.sampling);
    const RUNS: usize = 20000;
    const WARMUP: usize = 1024;
    let mut ns = vec![0; RUNS];
    println!("controllers,workload,ns_per_poll,p50_ns,p95_ns,p99_ns,button_edges");
    for players in [1, 2, 4] {
        while handles.len() < players {
            handles.push(driver.add());
        }
        assert_eq!(input.poll().iter().flatten().count(), players);
        for moving in [false, true] {
            let mut edges = 0;
            for k in 0..(WARMUP + RUNS) {
                let held = moving && k % 40 < 20;
                let stick = if moving {
                    (k as i16).wrapping_mul(313)
                } else {
                    0
                };
                for h in &handles {
                    // SAFETY: these are live joystick handles opened above.
                    unsafe {
                        assert!((driver.set_axis)(*h, 0, stick));
                        assert!((driver.set_button)(*h, 0, held));
                    }
                }
                let before = Instant::now();
                let now = input.ticks_ns() / 1_000_000;
                let frames = input.poll_timed_edges(sampling, |i, f, _| {
                    black_box(mappers[i].update(&f, 0, now));
                    edges += usize::from(k >= WARMUP);
                });
                let mut pressed = 0;
                for i in 0..players {
                    let sample = mappers[i].update(frames[i].as_ref().unwrap(), 0, now);
                    pressed += usize::from(sample.buttons & 2 != 0);
                    black_box(sample);
                }
                let dt = before.elapsed().as_nanos() as u64;
                assert_eq!(pressed, usize::from(held) * players);
                assert_eq!(frames[0].unwrap().axes[0], stick);
                if k >= WARMUP {
                    ns[k - WARMUP] = dt;
                }
            }
            ns.sort_unstable();
            let workload = if moving { "stick_button" } else { "neutral" };
            println!(
                "{players},{workload},{},{},{},{},{edges}",
                ns.iter().sum::<u64>() / RUNS as u64,
                ns[RUNS / 2],
                ns[RUNS * 95 / 100],
                ns[RUNS * 99 / 100]
            );
            assert_eq!(edges, usize::from(moving) * RUNS / 20 * players);
        }
    }
    for h in handles {
        // SAFETY: close our own reference before Input drops SDL.
        unsafe { (driver.close)(h) };
    }
}

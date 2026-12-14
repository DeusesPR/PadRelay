//! Process-wide counting allocator. Recording is off except around the steady
//! measured `Mapper::update` calls, so setup, JSON, and printing are ignored.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub struct AllocCount {
    pub allocs: u64,
    pub deallocs: u64,
    pub bytes: u64,
}

impl PartialEq for AllocCount {
    fn eq(&self, other: &Self) -> bool {
        self.allocs == other.allocs && self.deallocs == other.deallocs && self.bytes == other.bytes
    }
}

impl Eq for AllocCount {}

struct Counting {
    recording: AtomicBool,
    allocs: AtomicU64,
    deallocs: AtomicU64,
    bytes: AtomicU64,
}

impl Counting {
    const fn new() -> Self {
        Self {
            recording: AtomicBool::new(false),
            allocs: AtomicU64::new(0),
            deallocs: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        }
    }

    fn note_alloc(&self, size: usize) {
        if self.recording.load(Ordering::Acquire) {
            self.allocs.fetch_add(1, Ordering::Relaxed);
            self.bytes
                .fetch_add(u64::try_from(size).unwrap_or(u64::MAX), Ordering::Relaxed);
        }
    }

    fn note_dealloc(&self) {
        if self.recording.load(Ordering::Acquire) {
            self.deallocs.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn reset(&self) {
        self.allocs.store(0, Ordering::Relaxed);
        self.deallocs.store(0, Ordering::Relaxed);
        self.bytes.store(0, Ordering::Relaxed);
    }

    pub fn record(&self, on: bool) {
        self.recording.store(on, Ordering::Release);
    }

    pub fn snapshot(&self) -> AllocCount {
        AllocCount {
            allocs: self.allocs.load(Ordering::Acquire),
            deallocs: self.deallocs.load(Ordering::Acquire),
            bytes: self.bytes.load(Ordering::Acquire),
        }
    }
}

// SAFETY: every method forwards to `System` with the same pointer and layout
// the caller passed in, then updates counters. The counters do not allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: `layout` satisfies `GlobalAlloc::alloc`.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.note_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.note_dealloc();
        // SAFETY: `ptr` came from this allocator with `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: `ptr` came from this allocator with `layout`; `new_size` is the
        // requested size from the caller.
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            self.note_dealloc();
            self.note_alloc(new_size);
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOC: Counting = Counting::new();

pub fn prove_isolated() -> Result<(), String> {
    ALLOC.reset();
    ALLOC.record(true);
    drop(std::hint::black_box(Box::new(0x5349_5352u32)));
    let on = ALLOC.snapshot();
    ALLOC.record(false);
    if on.allocs == 0 || on.deallocs == 0 || on.bytes < 4 {
        return Err("counting allocator did not observe an isolated test allocation".to_string());
    }
    ALLOC.reset();
    let before = ALLOC.snapshot();
    drop(std::hint::black_box(Box::new(1u8)));
    if ALLOC.snapshot() != before {
        return Err(
            "counting allocator recorded an allocation while recording was off".to_string(),
        );
    }
    ALLOC.reset();
    Ok(())
}

pub fn reset() {
    ALLOC.reset();
}

pub fn record(on: bool) {
    ALLOC.record(on);
}

pub fn snapshot() -> AllocCount {
    ALLOC.snapshot()
}

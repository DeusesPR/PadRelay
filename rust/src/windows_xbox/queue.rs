//! Bounded Xbox 360 input report queue with transition preservation and neutral drain.
//!
//! Mirrors `input/viiperdevice/xbox_queue.go` and `xbox_local_windows.go`:
//! - Fixed 128-slot ring buffer per endpoint.
//! - Stick-only updates and monotonic trigger sweeps coalesce in place while
//!   preserving every button transition, trigger peak, and release.
//! - Shutdown serializes a guaranteed final neutral report with the USB/IP writer.
//!
//! Upstream credits:
//! - SISR v0.6.2 and VIIPER v0.9.0: copyright 2025-2026 Peter Repukat (Alia5), GPL-3.0-or-later.
//! - PadRelay modifications: copyright 2026 PadRelay contributors, GPL-3.0-or-later.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::xbox360::InputState;

pub const QUEUE_CAPACITY: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopOutcome {
    Report(InputState),
    Timeout,
    Cancelled,
    Closed,
}

struct QueueInner {
    reports: [InputState; QUEUE_CAPACITY],
    head: usize,
    count: usize,
    overflows: u64,
    closed: bool,
    final_neutral: bool,
    final_ack: bool,
}

pub struct InputQueue {
    mu: Mutex<QueueInner>,
    cv: Condvar,
}

impl InputQueue {
    pub fn new() -> Self {
        let mut inner = QueueInner {
            reports: [InputState::NEUTRAL; QUEUE_CAPACITY],
            head: 0,
            count: 0,
            overflows: 0,
            closed: false,
            final_neutral: false,
            final_ack: false,
        };
        inner.push(InputState::NEUTRAL);
        Self {
            mu: Mutex::new(inner),
            cv: Condvar::new(),
        }
    }

    pub fn push(&self, state: InputState) -> bool {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard.closed || guard.final_neutral {
            return false;
        }
        guard.push(state);
        self.cv.notify_all();
        true
    }

    /// Wakes any reader waiting in `pop_wait` (e.g., when a pending URB is unlinked).
    pub fn wake(&self) {
        let _guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        self.cv.notify_all();
    }

    /// Waits up to `timeout` for the next queued input report.
    /// `is_cancelled` is checked while holding the queue mutex to avoid lost wakeups.
    pub fn pop_wait<F>(&self, timeout: Duration, mut is_cancelled: F) -> PopOutcome
    where
        F: FnMut() -> bool,
    {
        let deadline = Instant::now() + timeout;
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if guard.closed {
                return PopOutcome::Closed;
            }
            if is_cancelled() {
                return PopOutcome::Cancelled;
            }
            if guard.count > 0 {
                return PopOutcome::Report(guard.pop());
            }
            let now = Instant::now();
            if now >= deadline {
                return PopOutcome::Timeout;
            }
            let remaining = deadline.saturating_duration_since(now);
            let (g, wait_res) = self
                .cv
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
            if wait_res.timed_out() && guard.count == 0 && !guard.closed && !is_cancelled() {
                return PopOutcome::Timeout;
            }
        }
    }

    /// Requests that the transport write a neutral release report and waits up to
    /// `timeout` for the write+flush acknowledgement.
    pub fn drain_neutral(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard.closed {
            return false;
        }
        guard.final_neutral = true;
        // Supersede pending gameplay, including any held buttons that were
        // queued before the driver posted its next interrupt request.
        guard.count = 0;
        guard.push(InputState::NEUTRAL);
        self.cv.notify_all();

        while !guard.final_ack && !guard.closed {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (g, _) = self
                .cv
                .wait_timeout(guard, deadline.saturating_duration_since(now))
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
        }
        guard.final_ack
    }

    /// Checked by the transport writer under its write lock before emitting an EP1 IN reply.
    pub fn is_draining_neutral(&self) -> bool {
        let guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.final_neutral
    }

    /// Signaled by the transport writer after flushing the final neutral report.
    pub fn ack_final_neutral(&self) {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.final_ack = true;
        self.cv.notify_all();
    }

    pub fn close(&self) {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.closed = true;
        self.cv.notify_all();
    }

    #[cfg(test)]
    pub fn overflows(&self) -> u64 {
        self.mu.lock().unwrap_or_else(|e| e.into_inner()).overflows
    }
}

impl QueueInner {
    fn push(&mut self, state: InputState) {
        let tail = (self.head + self.count) % QUEUE_CAPACITY;
        if self.count != 0 {
            let last_idx = (tail + QUEUE_CAPACITY - 1) % QUEUE_CAPACITY;
            let last = &mut self.reports[last_idx];
            if last.buttons == state.buttons {
                if last.lt == state.lt && last.rt == state.rt {
                    *last = state;
                    return;
                }
                if self.count >= 2 {
                    let prev_idx = (tail + QUEUE_CAPACITY - 2) % QUEUE_CAPACITY;
                    let prev = self.reports[prev_idx];
                    let last_val = self.reports[last_idx];
                    if prev.buttons == state.buttons
                        && continues(prev.lt, last_val.lt, state.lt)
                        && continues(prev.rt, last_val.rt, state.rt)
                    {
                        self.reports[last_idx] = state;
                        return;
                    }
                }
            }
        }
        if self.count == QUEUE_CAPACITY {
            self.overflows = self.overflows.saturating_add(1);
            self.head = (self.head + 1) % QUEUE_CAPACITY;
        } else {
            self.count += 1;
        }
        self.reports[tail] = state;
    }

    fn pop(&mut self) -> InputState {
        let state = self.reports[self.head];
        self.head = (self.head + 1) % QUEUE_CAPACITY;
        self.count -= 1;
        state
    }
}

fn continues(a: u8, b: u8, c: u8) -> bool {
    (a == b && b == c) || (a < b && b < c) || (a > b && b > c)
}

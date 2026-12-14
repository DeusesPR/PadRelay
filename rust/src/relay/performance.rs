//! Paced delivery test, separate from the unpaced mapper and SDL benchmarks.
//! Every endpoint is a private test connection. The test never opens a driver,
//! a game, the desktop backend, an actual controller or a settings directory.

use super::{DesktopState, Devices, Frame, Library, Play, SLOTS};
#[cfg(target_os = "linux")]
use crate::linux_output::measurement_pair;
#[cfg(windows)]
use crate::windows_xbox::measurement_pair;
use std::{
    thread,
    time::{Duration, Instant},
};

struct Loopback<F>(Vec<F>);

impl<F: FnMut(u64, [i16; 6]) -> Result<(), String>> Devices for Loopback<F> {
    fn send(&mut self, slot: usize, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        (self.0[slot])(buttons, axes)
    }
    fn keys(&mut self, _: DesktopState, _: [i32; 2]) -> Result<(), String> {
        unreachable!("stock profile requested desktop output")
    }
    fn unplug(&mut self, _: usize) {
        unreachable!()
    }
    fn pause(&mut self) -> Result<(), String> {
        unreachable!()
    }
}

#[cfg(windows)]
fn process_cpu() -> Duration {
    // GetProcessTimes measures this entire process including the readers.
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    impl FileTime {
        fn ticks(&self) -> u64 {
            u64::from(self.high) << 32 | u64::from(self.low)
        }
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(
            handle: isize,
            start: *mut FileTime,
            end: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let mut times: [FileTime; 4] = Default::default();
    let [start, end, kernel, user] = &mut times;
    // SAFETY: All four outputs are valid FILETIME buffers. GetCurrentProcess
    // returns a pseudo handle that requires no cleanup.
    assert_ne!(
        unsafe { GetProcessTimes(GetCurrentProcess(), start, end, kernel, user) },
        0
    );
    Duration::from_nanos(100 * (kernel.ticks() + user.ticks()))
}

#[cfg(target_os = "linux")]
fn process_cpu() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the output is a writable native timespec.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) },
        0
    );
    Duration::new(time.tv_sec as _, time.tv_nsec as _)
}

fn run<F, R>(name: &str, players: usize, seconds: usize, pair: impl Fn(usize) -> (F, R))
where
    F: FnMut(u64, [i16; 6]) -> Result<(), String>,
    R: FnMut() -> Option<bool> + Send + 'static,
{
    let bursts = seconds * 250;
    let mut endpoints = Loopback(Vec::with_capacity(players));
    let mut peers = Vec::with_capacity(players);
    let mut sent = vec![Vec::new(); players];
    let mut times = Vec::with_capacity(players * bursts * 4);
    let mut frames = [Frame::default(); SLOTS];
    let library = Library::default();
    let mut play = Play::default();
    play.select(
        &mut endpoints,
        &library,
        [0; SLOTS],
        &[None; SLOTS],
        [true; SLOTS],
    )
    .unwrap();

    for (slot, sender) in sent.iter_mut().enumerate() {
        sender.reserve_exact(bursts);
        let (mut out, mut receive) = pair(slot);
        out(0, [0; 6]).unwrap();
        assert_eq!(
            receive(),
            Some(false),
            "Pad {} did not start neutral",
            slot + 1
        );
        endpoints.0.push(out);
        peers.push(receive);
    }
    // Bind and validate every endpoint before any thread waits at the
    // barrier. An attach failure must not leave a waiting peer behind.
    let ready = std::sync::Arc::new(std::sync::Barrier::new(players + 1));
    let mut readers = Vec::with_capacity(players);
    for (slot, mut receive) in peers.into_iter().enumerate() {
        let barrier = ready.clone();
        readers.push(thread::spawn(move || {
            let mut stamps = Vec::with_capacity(bursts);
            let mut held = false;
            barrier.wait();
            let limit = Instant::now() + Duration::from_secs(seconds as u64 + 5);
            while stamps.len() < bursts {
                let report = receive();
                let now = Instant::now();
                assert!(
                    now < limit,
                    "Pad {} received only {} transitions",
                    slot + 1,
                    stamps.len()
                );
                if let Some(next) = report
                    && next != held
                {
                    held = next;
                    stamps.push(now);
                }
            }
            // Keep the peer connected until the last axis batch has been sent.
            (stamps, receive)
        }));
    }

    let mut late = 0;
    let mut worst = Duration::ZERO;
    ready.wait();
    let cpu = process_cpu();
    let start = Instant::now();
    for batch in 0..bursts {
        let due = start + Duration::from_millis(batch as u64 * 4);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
        let slip = Instant::now().saturating_duration_since(due);
        worst = worst.max(slip);
        late += usize::from(slip >= Duration::from_millis(4));

        // Same stimulus as standalone/TestRelayPerformance. Do not skip
        // scheduled samples if the system woke us late.
        for i in 0..4 {
            for slot in 0..players {
                let frame = &mut frames[slot];
                if i == 0 {
                    frame.buttons ^= 1;
                } else {
                    frame.axes[0] = frame.axes[0].wrapping_add(1453);
                }
                let now = Instant::now();
                let t = now.duration_since(start).as_millis() as u64;
                let action = play
                    .sample(&mut endpoints, &library, slot, *frame, t)
                    .unwrap();
                let elapsed = now.elapsed();
                assert!(action.is_none());
                times.push(elapsed);
                if i == 0 {
                    sent[slot].push(now);
                }
            }
        }
    }
    let wall = start.elapsed();
    let cpu = process_cpu() - cpu;
    let mut deliveries = Vec::with_capacity(players * bursts);
    for (reader, sent) in readers.into_iter().zip(sent) {
        let (received, _peer) = reader.join().unwrap();
        assert_eq!(received.len(), sent.len());
        deliveries.extend(received.into_iter().zip(sent).map(|(end, begin)| {
            end.checked_duration_since(begin)
                .expect("unexpected button transition")
        }));
    }
    assert_eq!(deliveries.len(), players * bursts);
    times.sort_unstable();
    deliveries.sort_unstable();
    let pct = |v: &[Duration], p: usize| v[(p * v.len()).div_ceil(100) - 1].as_nanos();
    let above =
        |us| deliveries.len() - deliveries.partition_point(|t| *t < Duration::from_micros(us));
    println!(
        "{name},{players},{:.3},{:.3},{:.4},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        wall.as_secs_f64() * 1000.,
        cpu.as_secs_f64() * 1000.,
        cpu.as_secs_f64() * 100. / wall.as_secs_f64(),
        times.len(),
        pct(&times, 50),
        pct(&times, 95),
        pct(&times, 99),
        pct(&times, 100),
        deliveries.len(),
        pct(&deliveries, 50),
        pct(&deliveries, 95),
        pct(&deliveries, 99),
        pct(&deliveries, 100),
        above(1000),
        above(4000),
        late,
        worst.as_nanos()
    );
}

#[test]
#[ignore = "paced report delivery through private simulated endpoints"]
fn paced_delivery() {
    let seconds = std::env::var("PADRELAY_MEASURE_SECONDS")
        .map(|s| s.parse::<usize>().expect("use whole seconds"))
        .unwrap_or(1);
    assert!((1..=60).contains(&seconds));
    println!(
        "transport,players,wall_ms,cpu_ms,core_pct,reports,p50_ns,p95_ns,p99_ns,max_ns,edges,read50_ns,read95_ns,read99_ns,readmax_ns,read_ge_1ms,read_ge_4ms,catchups,max_late_ns"
    );
    for count in [1, 2, 4] {
        #[cfg(windows)]
        run("xbox_queue", count, seconds, |slot| {
            let (mut output, peer) = crate::windows_xbox::queue_pair(slot);
            (move |buttons, axes| output.submit(buttons, axes), peer)
        });
        let transport = if cfg!(windows) {
            "usbip_loopback"
        } else {
            "evdev_socket"
        };
        run(transport, count, seconds, |slot| {
            let (mut output, peer) = measurement_pair(slot);
            (move |buttons, axes| output.submit(buttons, axes), peer)
        });
    }
}

mod polling;

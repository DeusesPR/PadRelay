//! Timed virtual SDL -> normal play polling -> private output reader.
//! This includes the wait between polls. It never opens real system input.
use super::{Duration, Instant, SLOTS, measurement_pair, process_cpu, thread};
use crate::{
    input::{Input, virtual_pad::with_controllers},
    relay::{Session, wait_for_poll},
};
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

// Keep the polling thread separate from the producer, simulated driver and
// output workers. Windows provides a cycle count. Do not convert it to time.
#[cfg(windows)]
fn poller_cost() -> u64 {
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0;
    // SAFETY: The pseudo handle refers to this thread, and cycles is writable.
    assert_ne!(
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) },
        0
    );
    cycles
}

#[cfg(target_os = "linux")]
fn poller_cost() -> u64 {
    let mut cpu = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: cpu is a writable native timespec.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut cpu) },
        0
    );
    Duration::new(cpu.tv_sec as _, cpu.tv_nsec as _).as_nanos() as u64
}

fn exercise(
    input: &mut Input,
    inject: &(dyn Fn(bool, i16) + Sync),
    count: usize,
    seconds: u64,
    moving: bool,
) {
    let mut session = Session::default();
    session.devices.private_endpoints = true;
    session.current.ids = std::array::from_fn(|i| input.slot_id(i));
    let ids = session.current.ids;
    assert_eq!(ids.iter().flatten().count(), count);
    let mut edges = Vec::with_capacity(64);
    session
        .play
        .select(
            &mut session.devices,
            &session.library,
            [0; SLOTS],
            &[None; SLOTS],
            [true; SLOTS],
        )
        .unwrap();

    let mut peers = Vec::new();
    for (slot, destination) in session.devices.pads.iter_mut().enumerate().take(count) {
        let (mut out, mut receive) = measurement_pair(slot);
        out.submit(0, [0; 6]).unwrap();
        assert_eq!(receive(), Some(false));
        *destination = Some(out);
        peers.push(receive);
    }
    let mut poll = |input: &mut Input| {
        let ms = input.ticks_ns() / 1_000_000;
        session.poll(input, &mut edges, ms).unwrap();
        assert_eq!(session.current.ids, ids);
        assert!(session.play.running);
    };
    for _ in 0..64 {
        poll(input);
    }

    let n = if moving { seconds as usize * 250 } else { 0 };
    let barrier = Arc::new(Barrier::new(count + 2));
    let done = Arc::new(AtomicBool::new(false));
    let mut readers = Vec::with_capacity(count);
    for mut read in peers {
        let ready = barrier.clone();
        let stop = done.clone();
        readers.push(thread::spawn(move || {
            let mut stamps = Vec::with_capacity(n);
            let mut held = false;
            ready.wait();
            let deadline = Instant::now() + Duration::from_secs(seconds + 6);
            // Linux sends only changes. Windows also completes quiet reads
            // every 4 ms. Keep these running to count the idle cost.
            while stamps.len() < n || (cfg!(windows) && !stop.load(Ordering::Acquire)) {
                assert!(
                    Instant::now() < deadline,
                    "reader only received {} of {} transitions",
                    stamps.len(),
                    n
                );
                if let Some(down) = read()
                    && down != held
                {
                    stamps.push(Instant::now());
                    held = down;
                }
            }
            (stamps, read)
        }));
    }

    let (_tx, rx) = mpsc::channel();
    let mut intervals = Vec::with_capacity(1500 * seconds as usize);
    let mut work = Vec::with_capacity(intervals.capacity());
    let (cpu, wall, sent, slip, cost) = thread::scope(|s| {
        let producer = s.spawn(|| {
            let mut sent = Vec::with_capacity(n);
            let mut slip = Duration::ZERO;
            barrier.wait();
            let start = Instant::now();
            for i in 0..n {
                let due = start + Duration::from_millis(i as u64 * 4);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    thread::sleep(wait);
                }
                let now = Instant::now();
                slip = slip.max(now.saturating_duration_since(due));
                sent.push(now);
                inject(i.is_multiple_of(2), (i as i16).wrapping_mul(1453));
            }
            (sent, slip)
        });
        let cpu = process_cpu();
        let cost = poller_cost();
        let start = Instant::now();
        let until = start + Duration::from_secs(seconds);
        barrier.wait();
        let mut previous = None;
        loop {
            let begin = Instant::now();
            poll(input);
            work.push(begin.elapsed());
            if let Some(prev) = previous {
                intervals.push(begin - prev);
            }
            previous = Some(begin);
            if begin >= until && producer.is_finished() {
                break;
            }
            assert!(wait_for_poll(&rx, ids, true, || input.play_wait()).is_none());
        }
        let wall = start.elapsed();
        let cost = poller_cost() - cost;
        let cpu = process_cpu() - cpu;
        // A deadline can race a final producer batch.
        poll(input);
        done.store(true, Ordering::Release);
        let (sent, slip) = producer.join().unwrap();
        (cpu, wall, sent, slip, cost)
    });
    let mut delivery = Vec::with_capacity(count * n);
    let mut keep = Vec::with_capacity(count);
    for (slot, reader) in readers.into_iter().enumerate() {
        let (received, read) = reader.join().unwrap();
        keep.push(read);
        assert_eq!(received.len(), n, "Pad {} transition count", slot + 1);
        for (&begin, end) in sent.iter().zip(received) {
            delivery.push(
                end.checked_duration_since(begin)
                    .expect("unexpected early edge"),
            );
        }
    }
    drop(session);
    intervals.sort_unstable();
    delivery.sort_unstable();
    work.sort_unstable();
    let pct = |v: &[Duration], p: usize| {
        if v.is_empty() {
            0
        } else {
            v[(p * v.len()).div_ceil(100) - 1].as_nanos()
        }
    };
    let kind = if moving { "active" } else { "idle" };
    println!(
        "{count},{kind},{:.3},{:.3},{:.4},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        wall.as_secs_f64() * 1000.,
        cpu.as_secs_f64() * 1000.,
        cpu.as_secs_f64() * 100. / wall.as_secs_f64(),
        work.len(),
        pct(&work, 50),
        pct(&work, 99),
        pct(&intervals, 50),
        pct(&intervals, 99),
        delivery.len(),
        pct(&delivery, 50),
        pct(&delivery, 95),
        pct(&delivery, 99),
        pct(&delivery, 100),
        delivery.len() - delivery.partition_point(|d| *d < Duration::from_millis(4)),
        slip.as_nanos(),
        cost
    );
}

#[test]
#[ignore = "requires a virtual-only SDL and simulated game readers"]
fn paced_polling() {
    let seconds =
        std::env::var("PADRELAY_MEASURE_SECONDS").map_or(1, |s| s.parse().expect("whole seconds"));
    assert!((1..=60).contains(&seconds));
    let unit = if cfg!(windows) { "cycles" } else { "cpu_ns" };
    println!(
        "players,workload,wall_ms,cpu_ms,core_pct,polls,work50_ns,work99_ns,interval50_ns,interval99_ns,edges,delivery50_ns,delivery95_ns,delivery99_ns,max_ns,ge4ms,max_late_ns,poller_{unit}"
    );
    for count in [1, 2, 4] {
        with_controllers(count, |input, inject| {
            for moving in [false, true] {
                exercise(input, inject, count, seconds, moving);
            }
        });
    }
}

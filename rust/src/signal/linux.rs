//! Nonblocking poll of one Linux hidraw status node.
//!
//! The worker blocks in `poll`. Drop writes a wake byte and joins. The caller
//! never blocks in `read`, and the node is opened read-only.

use std::ffi::CString;
use std::io::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::{REPORT_BUFFER, ReportWait, STATUS_WAIT, State};

pub(crate) fn spawn(path: &str, product: u16) -> Option<super::Monitor> {
    if !super::linux_node_ok(path, product, Path::new("/sys/class/hidraw")) {
        return None;
    }
    let state = Arc::new(State::default());
    let (wake_read, wake_write) = wake_pipe()?;
    let path = path.to_owned();
    let worker_state = Arc::clone(&state);
    let thread = thread::Builder::new()
        .name("sisr-puck-rssi".to_owned())
        .spawn(move || worker(path, product, wake_read, worker_state, STATUS_WAIT))
        .ok()?;
    Some(super::Monitor {
        state,
        thread: Mutex::new(Some(thread)),
        wake: wake_write,
    })
}

pub(crate) fn wake_reader(wake: &OwnedFd) {
    let byte = [1u8];
    // SAFETY: `wake` is the write end of this monitor's pipe and stays open
    // until after the worker joins.
    let _ = unsafe { libc::write(wake.as_raw_fd(), byte.as_ptr().cast(), 1) };
}

fn worker(path: String, product: u16, wake_read: OwnedFd, state: Arc<State>, budget: Duration) {
    if !super::linux_node_ok(&path, product, Path::new("/sys/class/hidraw")) {
        return;
    }
    let Some(dev) = open_node(&path) else {
        return;
    };
    set_nonblock(dev.as_raw_fd());
    let dev_fd = dev.as_raw_fd();
    let wake_fd = wake_read.as_raw_fd();
    super::reader_loop(&state, || wait_reports(dev_fd, wake_fd, &state, budget));
}

fn open_node(path: &str) -> Option<OwnedFd> {
    let index = super::linux_hidraw_index(path)?;
    let name = format!("/dev/hidraw{index}");
    let c_name = CString::new(name).ok()?;
    // SAFETY: the path is the rebuilt `/dev/hidrawN` from a parsed index.
    // Read-only, close-on-exec, and nonblocking: no write and no ioctl.
    let fd = unsafe {
        libc::open(
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: `open` returned a new descriptor.
    Some(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn wait_reports(dev: i32, wake: i32, state: &State, budget: Duration) -> ReportWait {
    let deadline = Instant::now() + budget;
    let mut buf = [0u8; REPORT_BUFFER];
    loop {
        if state.stop.load(std::sync::atomic::Ordering::Acquire) {
            return ReportWait::Stop;
        }
        let Some(millis) = super::remaining_ms(deadline) else {
            return ReportWait::Timeout;
        };
        let millis = i32::try_from(millis).unwrap_or(i32::MAX);
        let mut fds = [
            libc::pollfd {
                fd: dev,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` has two live descriptors and outlives the call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, millis) };
        if ready < 0 {
            let err = Error::last_os_error().raw_os_error();
            if err == Some(libc::EINTR) {
                continue;
            }
            return ReportWait::Stop;
        }
        if ready == 0 {
            return ReportWait::Timeout;
        }
        if fds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return ReportWait::Stop;
        }
        if fds[0].revents & libc::POLLIN != 0 {
            match read_report(dev, &mut buf) {
                Read::Again => continue,
                Read::Stop => return ReportWait::Stop,
                Read::Bytes(len) => {
                    if let Some(frame) = super::status_frame(&buf[..len]) {
                        return ReportWait::Status(frame);
                    }
                    continue;
                }
            }
        }
        if fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return ReportWait::Stop;
        }
    }
}

enum Read {
    Bytes(usize),
    Again,
    Stop,
}

fn read_report(fd: i32, buf: &mut [u8]) -> Read {
    // SAFETY: `fd` is the worker's read-only descriptor and `buf` is ours.
    let read = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
    if read < 0 {
        let err = Error::last_os_error().raw_os_error();
        if err == Some(libc::EINTR) || err == Some(libc::EAGAIN) || err == Some(libc::EWOULDBLOCK) {
            return Read::Again;
        }
        return Read::Stop;
    }
    if read == 0 {
        return Read::Stop;
    }
    Read::Bytes(usize::try_from(read).unwrap_or(0).min(buf.len()))
}

fn wake_pipe() -> Option<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` is a two-slot output buffer.
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
    if rc != 0 {
        return None;
    }
    // SAFETY: `pipe2` created both descriptors.
    Some(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn set_nonblock(fd: i32) {
    // SAFETY: `fd` is owned by the caller. Only the nonblocking flag is added.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags >= 0 {
        let _ = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    }
}

#[cfg(test)]
pub(crate) fn attach_fd(dev: OwnedFd, budget: Duration) -> Option<super::Monitor> {
    let state = Arc::new(State::default());
    let (wake_read, wake_write) = wake_pipe()?;
    set_nonblock(dev.as_raw_fd());
    let worker_state = Arc::clone(&state);
    let thread = thread::Builder::new()
        .name("sisr-puck-rssi".to_owned())
        .spawn(move || {
            let dev_fd = dev.as_raw_fd();
            let wake_fd = wake_read.as_raw_fd();
            super::reader_loop(&worker_state, || {
                wait_reports(dev_fd, wake_fd, &worker_state, budget)
            });
        })
        .ok()?;
    Some(super::Monitor {
        state,
        thread: Mutex::new(Some(thread)),
        wake: wake_write,
    })
}

#[cfg(test)]
mod tests {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::time::{Duration, Instant};

    use super::super::Reading;
    use super::*;

    fn seq_pair() -> (OwnedFd, OwnedFd) {
        let mut fds = [0; 2];
        let rc = unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                0,
                fds.as_mut_ptr(),
            )
        };
        assert_eq!(rc, 0, "socketpair {}", Error::last_os_error());
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
    }

    fn frame(dbm: i8) -> [u8; 13] {
        let mut bytes = [0u8; 13];
        bytes[0] = 0x7b;
        bytes[9] = dbm as u8;
        bytes
    }

    fn write_all(fd: &OwnedFd, bytes: &[u8]) {
        let wrote = unsafe { libc::write(fd.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
        assert_eq!(wrote, bytes.len() as isize, "{}", Error::last_os_error());
    }

    fn wait_until(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            if ready() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        ready()
    }

    #[test]
    fn poll_skips_noise_then_times_out() {
        let (read, write) = seq_pair();
        write_all(&write, &[0x45; 16]);
        write_all(&write, &frame(-35));
        let monitor = attach_fd(read, Duration::from_millis(150)).expect("reader");
        assert!(
            wait_until(Duration::from_secs(2), || {
                monitor.snapshot()
                    == Reading {
                        dbm: Some(-35),
                        min: Some(-35),
                        max: Some(-35),
                        packets: 1,
                        timeouts: 0,
                    }
            }),
            "snapshot {:?}",
            monitor.snapshot()
        );
        assert!(
            wait_until(Duration::from_secs(2), || {
                let snap = monitor.snapshot();
                snap.dbm.is_none() && snap.timeouts == 1 && snap.packets == 1
            }),
            "timeout {:?}",
            monitor.snapshot()
        );
        let started = Instant::now();
        drop(monitor);
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(write);
    }

    #[test]
    fn drop_wakes_a_blocked_poll() {
        let (read, write) = seq_pair();
        let monitor = attach_fd(read, STATUS_WAIT).expect("reader");
        let started = Instant::now();
        drop(monitor);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "drop took {:?}",
            started.elapsed()
        );
        drop(write);
    }
}

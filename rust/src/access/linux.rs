use super::device_rule::{self, Node};
use super::rendezvous;
use std::{
    fs::{self, File},
    io::{self, Write},
    mem::{size_of, zeroed},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::Path,
    time::Duration,
};

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn peer(stream: &UnixStream) -> io::Result<libc::ucred> {
    // SAFETY: SO_PEERCRED supplies the credentials recorded at connect,
    // independent of any data supplied by the process.
    unsafe {
        let mut peer: libc::ucred = zeroed();
        let mut n = size_of::<libc::ucred>() as libc::socklen_t;
        if libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &mut n,
        ) != 0
            || n as usize != size_of::<libc::ucred>()
            || peer.pid <= 1
            || peer.uid == 0
        {
            return Err(denied());
        }
        Ok(peer)
    }
}

fn controller(stream: &UnixStream) -> io::Result<File> {
    let mut version = 0u8;
    let mut iov = libc::iovec {
        iov_base: (&raw mut version).cast(),
        iov_len: 1,
    };
    let mut control = [0usize; 8];
    // SAFETY: recvmsg initializes the aligned control header and payload.
    // Accept exactly one descriptor. A malformed message terminates this
    // single-request process, so even superfluous descriptors are closed.
    unsafe {
        let mut msg: libc::msghdr = zeroed();
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(size_of::<RawFd>() as _) as _;
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        if libc::recvmsg(stream.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) != 1
            || version != 1
            || msg.msg_flags & (libc::MSG_CTRUNC | libc::MSG_TRUNC) != 0
        {
            return Err(denied());
        }
        let header = libc::CMSG_FIRSTHDR(&msg);
        if header.is_null()
            || (*header).cmsg_level != libc::SOL_SOCKET
            || (*header).cmsg_type != libc::SCM_RIGHTS
            || (*header).cmsg_len != libc::CMSG_LEN(size_of::<RawFd>() as _) as usize
        {
            return Err(denied());
        }
        let fd = libc::CMSG_DATA(header).cast::<RawFd>().read_unaligned();
        let device = File::from_raw_fd(fd);
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || flags & (libc::O_PATH | libc::O_ACCMODE) != libc::O_RDWR {
            return Err(denied());
        }
        Ok(device)
    }
}

fn belongs(data: &str, group: &str) -> bool {
    data.lines().any(|line| {
        line.strip_prefix("0::")
            .and_then(|path| path.strip_prefix(group))
            .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
    })
}

fn triton(data: &str) -> bool {
    matches!(
        data.lines().find_map(|line| line.strip_prefix("HID_ID=")),
        Some(
            "0003:000028DE:00001302"
                | "0005:000028DE:00001303"
                | "0003:000028DE:00001304"
                | "0003:000028DE:00001305"
        )
    )
}

// A wireless puck also exposes non-controller USB interfaces. The SDL
// Triton driver only uses ports 2 through 5 on either receiver. Exclude
// USB boot keyboard and mouse interfaces, including on a wired controller.
fn controller_port(data: &str, protocol: Option<u8>, interface: Option<u8>) -> bool {
    if !triton(data) {
        return false;
    }
    if data.lines().any(|s| s == "HID_ID=0005:000028DE:00001303") {
        return true;
    }
    if matches!(protocol, Some(1 | 2)) {
        return false;
    }
    data.lines().any(|s| s == "HID_ID=0003:000028DE:00001302") || matches!(interface, Some(2..=5))
}

fn controller_interface(path: &Path) -> bool {
    let Ok(data) = fs::read_to_string(path.join("uevent")) else {
        return false;
    };
    let attr = |name: &str| {
        fs::read_to_string(path.join("..").join(name))
            .ok()
            .and_then(|value| u8::from_str_radix(value.trim(), 16).ok())
    };
    controller_port(&data, attr("bInterfaceProtocol"), attr("bInterfaceNumber"))
}

fn group_for(peer: &libc::ucred) -> io::Result<File> {
    // Only a regular, logged-in user's own systemd slice can be selected.
    // Never fall back to a system slice, the root cgroup or a supplied path.
    let group = format!("/user.slice/user-{}.slice", peer.uid);
    let membership = fs::read_to_string(format!("/proc/{}/cgroup", peer.pid))?;
    if !belongs(&membership, &group) {
        return Err(denied());
    }
    File::open(format!("/sys/fs/cgroup{group}"))
}

fn numbered(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

// Only joystick input nodes below this particular HID interface. A puck can
// also have separate keyboard, mouse and other players' interfaces.
fn joystick(keys: &str) -> bool {
    // Linux x86-64 input capabilities are high-to-low 64-bit words.
    // BTN_JOYSTICK through BTN_THUMBR occupy bits 288..318.
    keys.split_ascii_whitespace()
        .rev()
        .nth(4)
        .and_then(|s| u64::from_str_radix(s, 16).ok())
        .is_some_and(|word| word & 0x7fff_ffff_0000_0000 != 0)
}

fn children(path: &Path, devices: &mut Vec<Node>) -> io::Result<()> {
    let inputs = match fs::read_dir(path) {
        Ok(inputs) => inputs,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for input in inputs {
        let input = input?;
        if !numbered(&input.file_name().to_string_lossy(), "input")
            || !joystick(&fs::read_to_string(input.path().join("capabilities/key"))?)
        {
            continue;
        }
        for entry in fs::read_dir(input.path())? {
            let entry = entry?;
            let name = entry.file_name();
            if !["event", "js"]
                .iter()
                .any(|prefix| numbered(&name.to_string_lossy(), prefix))
            {
                continue;
            }
            let text = fs::read_to_string(entry.path().join("dev"))?;
            let minor = text
                .trim()
                .strip_prefix("13:")
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or_else(denied)?;
            if devices.len() >= 9 {
                return Err(denied());
            }
            devices.push((13, minor));
        }
    }
    Ok(())
}

fn nodes(controller: &File) -> io::Result<(Vec<Node>, String)> {
    let meta = controller.metadata()?;
    if !meta.file_type().is_char_device() {
        return Err(denied());
    }
    let major = libc::major(meta.rdev());
    let minor = libc::minor(meta.rdev());
    let node = fs::canonicalize(format!("/sys/dev/char/{major}:{minor}"))?;
    if !node.starts_with("/sys/devices")
        || !node
            .file_name()
            .is_some_and(|s| numbered(&s.to_string_lossy(), "hidraw"))
        || fs::canonicalize(node.join("subsystem"))? != Path::new("/sys/class/hidraw")
    {
        return Err(denied());
    }
    let physical = node.join("device");
    if !controller_interface(&physical) {
        return Err(denied());
    }
    let mut devices = vec![(major, minor)];
    children(&physical.join("input"), &mut devices)?;
    let name = node
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(denied)?;
    Ok((devices, name.to_string()))
}

// udev RUN hook. Defer only this add notification while a direct Play
// session gets its Xbox endpoint. Never keep udev waiting for an offline
// pad or an unsuccessful attach. No files, commands, or input reports.
pub(super) fn settle(before: bool) {
    use std::{os::unix::net::UnixDatagram, time::Instant};
    let Ok(play) = rendezvous::address(rendezvous::PLAY) else {
        return;
    };
    let Ok(probe) = UnixDatagram::unbound() else {
        return;
    };
    if probe.connect_addr(&play).is_err() {
        return;
    }
    let Ok(path) = std::env::var("DEVPATH") else {
        return;
    };
    if !path.starts_with("/devices/") || path.contains("..") {
        return;
    }
    let dir = Path::new("/sys").join(&path[1..]);
    let Some(name) = dir.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    // A controller with no active request gets only the discovery window.
    // Once the relay has an Xbox endpoint and is waiting on the service,
    // keep both add events behind the same bounded lease handshake.
    let discovery = Instant::now() + Duration::from_millis(400);
    let deadline = discovery + Duration::from_millis(rendezvous::LEASE_TIMEOUT_MS);
    if numbered(name, "input") {
        let Ok(phys) = fs::read_to_string(dir.join("phys")) else {
            return;
        };
        let Some(port) = phys
            .trim()
            .strip_prefix("padrelay-next/")
            .filter(|s| numbered(s, "port"))
        else {
            return;
        };
        let Ok(pending) = rendezvous::address(port) else {
            return;
        };
        while probe.connect_addr(&play).is_ok()
            && probe.connect_addr(&pending).is_ok()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        return;
    }
    let child;
    let name = if numbered(name, "hidraw") {
        if !controller_interface(&dir.join("device")) {
            return;
        }
        if before {
            // The HID parent was announced just before this event. Let games
            // finish that enumeration before the seat grants hidraw access.
            std::thread::sleep(Duration::from_millis(60));
            return;
        }
        name
    } else {
        if !controller_interface(&dir) {
            return;
        }
        let Ok(mut entries) = fs::read_dir(dir.join("hidraw")) else {
            return;
        };
        let Some(Ok(entry)) = entries.next() else {
            return;
        };
        child = entry.file_name();
        let Some(name) = child.to_str().filter(|s| numbered(s, "hidraw")) else {
            return;
        };
        // Most desktops first grant access when processing the child.
        // Never wait on a parent for an event queued behind it.
        if !fs::metadata(Path::new("/dev").join(name))
            .is_ok_and(|m| m.uid() != 0 || m.mode() & 0o066 != 0)
        {
            return;
        }
        name
    };
    let Ok(ready) = rendezvous::address(name) else {
        return;
    };
    let Ok(pending) = rendezvous::address(&rendezvous::pending(name)) else {
        return;
    };
    let mut requested = false;
    while probe.connect_addr(&play).is_ok()
        && probe.connect_addr(&ready).is_err()
        && Instant::now() < deadline
    {
        if probe.connect_addr(&pending).is_ok() {
            requested = true;
        } else if requested || Instant::now() >= discovery {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn finished(
    socket: &UnixStream,
    controller: &File,
    pid: &OwnedFd,
    timeout: i32,
) -> io::Result<bool> {
    // No reading of input reports. Even a peer that passes its socket to
    // another process cannot keep a lease after exit or physical unplug.
    let mut fds = [
        libc::pollfd {
            fd: socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: controller.as_raw_fd(),
            events: 0,
            revents: 0,
        },
        libc::pollfd {
            fd: pid.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    // SAFETY: all descriptors remain owned for the duration of poll.
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(rc != 0)
}

pub(super) fn serve() -> io::Result<()> {
    // systemd Accept=yes supplies the connected socket on stdin.
    // Duplicate it because stdin itself is still owned by the runtime.
    let mut socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(1)))?;
    let who = peer(&socket)?;
    // SAFETY: pid comes from SO_PEERCRED. A successful pidfd_open returns
    // one new descriptor, used only for detecting process termination.
    let pid = unsafe { libc::syscall(libc::SYS_pidfd_open, who.pid, 0) };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }
    let pid = unsafe { OwnedFd::from_raw_fd(pid as _) };
    let group = group_for(&who)?;
    let controller = controller(&socket)?;
    let (devices, name) = nodes(&controller)?;
    if finished(&socket, &controller, &pid, 0)? {
        return Ok(());
    }
    let _lease = device_rule::attach(&group, &devices)?;
    let _ready = rendezvous::mark(&name);
    if !finished(&socket, &controller, &pid, 0)? {
        socket.write_all(&[1])?;
        finished(&socket, &controller, &pid, -1)?;
    }
    Ok(())
}

#[test]
fn restrict_to_current_slice_and_gamepad_only() {
    let scope = "/user.slice/user-1000.slice";
    assert!(belongs(
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/game.scope",
        scope
    ));
    for bad in [
        "0::/",
        "0::/system.slice",
        "0::/user.slice/user-10000.slice",
        "0::/user.slice/user-1000.slice-bad",
        "1:devices:/user.slice/user-1000.slice",
    ] {
        assert!(!belongs(bad, scope));
    }
    for id in [
        "0003:000028DE:00001302",
        "0005:000028DE:00001303",
        "0003:000028DE:00001304",
        "0003:000028DE:00001305",
    ] {
        assert!(triton(&format!("HID_ID={id}\nHID_NAME=Example")));
    }
    for bad in [
        "0003:0000045E:0000028E",
        "0003:000028DE:000011FF",
        "0003:000028DE:00001302x",
        "0003:000028DE:00001303",
    ] {
        assert!(!triton(&format!("HID_ID={bad}")));
    }
    for product in ["1304", "1305"] {
        let dongle = format!("HID_ID=0003:000028DE:0000{product}");
        for interface in 0..=6 {
            assert_eq!(
                controller_port(&dongle, Some(0), Some(interface)),
                (2..=5).contains(&interface)
            );
        }
        assert!(!controller_port(&dongle, None, None));
    }
    for protocol in [1, 2] {
        assert!(!controller_port(
            "HID_ID=0003:000028DE:00001302",
            Some(protocol),
            Some(0)
        ));
    }
    assert!(controller_port(
        "HID_ID=0003:000028DE:00001302",
        Some(0),
        Some(2)
    ));
    assert!(controller_port("HID_ID=0005:000028DE:00001303", None, None));
    assert!(joystick("1000000000000 0 0 0 0"));
    assert!(!joystick("70000 0 0 0 0"));
    assert!(!joystick("ffff ffff ffff ffff"));
}

//! A connection to the installed, socket-activated controller access helper.
//! Never wait for the service manager or run a privileged command on the input thread.
use super::{Access, Guard, Protection};
use crate::rendezvous;
use std::{
    ffi::CStr,
    fs::File,
    io::{self, Read},
    mem::{size_of, zeroed},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            fs::{FileTypeExt, OpenOptionsExt},
            net::{UnixDatagram, UnixStream},
        },
    },
};

const SOCKET: &[u8] = b"/run/padrelay-next-input.sock\0";

pub(in crate::input) struct Lease {
    stream: UnixStream,
    // The same independent descriptor doubles as the sound port. No new
    // reader may open the controller once the device rule is in effect.
    audio: File,
    // Let udev distinguish a live request for this exact node from a pad
    // with no working Xbox output. The kernel clears it on exit or failure.
    pending: Option<UnixDatagram>,
    deadline: u64,
    active: bool,
}

fn index(path: &CStr) -> Option<u32> {
    let suffix = path.to_bytes().strip_prefix(b"/dev/hidraw")?;
    if suffix.is_empty()
        || suffix.len() > 5
        || !suffix.iter().all(u8::is_ascii_digit)
        || (suffix.len() > 1 && suffix[0] == b'0')
    {
        return None;
    }
    std::str::from_utf8(suffix).ok()?.parse().ok()
}

fn connect() -> io::Result<UnixStream> {
    // SAFETY: the literal fits sun_path including its NUL. The fresh socket
    // is owned on all error paths, and never inherited by a game.
    unsafe {
        let fd = libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let sock = OwnedFd::from_raw_fd(fd);
        let mut addr: libc::sockaddr_un = zeroed();
        addr.sun_family = libc::AF_UNIX as _;
        std::ptr::copy_nonoverlapping(
            SOCKET.as_ptr(),
            addr.sun_path.as_mut_ptr().cast(),
            SOCKET.len(),
        );
        if libc::connect(
            fd,
            (&raw const addr).cast(),
            size_of::<libc::sockaddr_un>() as _,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut peer: libc::ucred = zeroed();
        let mut n = size_of::<libc::ucred>() as libc::socklen_t;
        if libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &mut n,
        ) != 0
            || n as usize != size_of::<libc::ucred>()
            || peer.uid != 0
        {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        Ok(UnixStream::from(sock))
    }
}

fn send_controller(socket: &UnixStream, file: &File) -> io::Result<()> {
    let mut version = 1u8;
    let mut iov = libc::iovec {
        iov_base: (&raw mut version).cast(),
        iov_len: 1,
    };
    let mut control = [0usize; 8];
    // SAFETY: the control buffer is aligned, sized for one SCM_RIGHTS fd
    // and live through sendmsg. The kernel duplicates the open file.
    unsafe {
        let mut msg: libc::msghdr = zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(size_of::<RawFd>() as _) as _;
        let header = libc::CMSG_FIRSTHDR(&msg);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as _) as _;
        libc::CMSG_DATA(header)
            .cast::<RawFd>()
            .write_unaligned(file.as_raw_fd());
        if libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) != 1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn controller(path: &CStr, product: u16) -> Option<File> {
    let n = index(path)?;
    let file = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/dev/hidraw{n}"))
        .ok()?;
    if !file.metadata().ok()?.file_type().is_char_device() {
        return None;
    }
    // HIDIOCGRAWINFO, linux/hidraw.h. Check what the open descriptor
    // actually addresses, including the device bus. Never trust a recycled name.
    #[derive(Default)]
    #[repr(C)]
    struct Identity {
        bus: u32,
        vendor: u16,
        product: u16,
    }
    let mut identity = Identity::default();
    // SAFETY: hidraw_devinfo is exactly a u32 and two u16 values.
    if unsafe { libc::ioctl(file.as_raw_fd(), 0x8008_4803, &raw mut identity) } < 0
        || !matches!(identity.bus, 3 | 5)
        || identity.vendor != 0x28de
        || identity.product != product
    {
        return None;
    }
    Some(file)
}

impl Lease {
    pub(super) fn open(
        _: &libloading::Library,
        path: &CStr,
        product: u16,
        now: u64,
    ) -> Result<Self, Protection> {
        let n = index(path).ok_or(Protection::Unavailable)?;
        let stream = connect().map_err(|_| Protection::Unavailable)?;
        let audio = controller(path, product).ok_or(Protection::Unavailable)?;
        let pending = rendezvous::mark(&rendezvous::pending(&format!("hidraw{n}")));
        send_controller(&stream, &audio).map_err(|_| Protection::Unavailable)?;
        Ok(Self {
            stream,
            audio,
            pending,
            deadline: now.saturating_add(rendezvous::LEASE_TIMEOUT_MS),
            active: false,
        })
    }
}

impl Guard {
    pub(in crate::input) fn audio_port(&self, id: u32) -> Option<File> {
        let lease = self.lease.as_ref().filter(|_| self.id == Some(id))?;
        lease.audio.try_clone().ok()
    }
}

impl Access for Lease {
    fn poll(&mut self, now: u64) -> Protection {
        let mut byte = [0];
        match self.stream.read(&mut byte) {
            Ok(1) if !self.active && byte[0] == 1 => {
                self.active = true;
                self.pending = None;
                Protection::Active
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                if self.active {
                    Protection::Active
                } else if now < self.deadline {
                    Protection::Starting
                } else {
                    Protection::Unavailable
                }
            }
            _ => Protection::Unavailable,
        }
    }
}

#[test]
fn only_canonical_hidraw_names_are_candidates() {
    assert_eq!(index(c"/dev/hidraw0"), Some(0));
    assert_eq!(index(c"/dev/hidraw135"), Some(135));
    for name in [
        c"hidraw0",
        c"/dev/hidraw",
        c"/dev/hidraw00",
        c"/dev/hidraw+1",
        c"/dev/input/event0",
        c"/dev/hidraw1/../other",
    ] {
        assert!(index(name).is_none());
    }
}

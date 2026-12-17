//! Kernel-owned presence markers. A marker conveys no authority or data,
//! it can only shorten a bounded udev notification delay. Both processes
//! closing or crashing immediately releases their names.
use std::{
    io,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixDatagram},
    },
};

pub const PLAY: &str = "play";
/// The relay and the add-event hooks must agree on the maximum time a
/// socket-activated service can take to acknowledge a controller.
pub const LEASE_TIMEOUT_MS: u64 = 3_000;

pub fn pending(hidraw: &str) -> String {
    format!("pending.{hidraw}")
}

pub fn address(name: &str) -> io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(format!("io.github.deusespr.padrelay-next.input.{name}"))
}

pub fn mark(name: &str) -> Option<UnixDatagram> {
    UnixDatagram::bind_addr(&address(name).ok()?).ok()
}

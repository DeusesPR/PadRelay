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

pub fn address(name: &str) -> io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(format!("io.github.deusespr.padrelay-next.input.{name}"))
}

pub fn mark(name: &str) -> Option<UnixDatagram> {
    UnixDatagram::bind_addr(&address(name).ok()?).ok()
}

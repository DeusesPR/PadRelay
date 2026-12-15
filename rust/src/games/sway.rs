//! Sway's read-only GET_TREE request reports the focused client PID. Never
//! promote the last XWayland client to foreground on a Wayland desktop.
//! Protocol: https://man.archlinux.org/man/sway-ipc.7.en
use serde::Deserialize;
use std::{
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::PathBuf,
    time::Duration,
};

const TREE: u32 = 4;
const LIMIT: usize = 1024 * 1024;

// Ignore titles, app IDs and everything else in the response.
#[derive(Deserialize)]
struct Node {
    pid: Option<u32>,
    #[serde(default)]
    focused: bool,
    #[serde(default)]
    nodes: Vec<Node>,
    #[serde(default)]
    floating_nodes: Vec<Node>,
}

impl Node {
    fn focused_pid(&self) -> Option<u32> {
        if self.focused {
            return self.pid.filter(|&p| p != 0);
        }
        self.nodes
            .iter()
            .chain(&self.floating_nodes)
            .find_map(Node::focused_pid)
    }
}

pub(super) struct Display(PathBuf);
impl Display {
    pub fn open() -> Option<Self> {
        let path = PathBuf::from(std::env::var_os("SWAYSOCK")?);
        if !path.is_absolute() {
            return None;
        }
        let info = path.symlink_metadata().ok()?;
        (info.file_type().is_socket() && info.uid() == unsafe { libc::geteuid() })
            .then_some(Self(path))
    }

    pub fn pid(&self) -> Option<u32> {
        let mut socket = UnixStream::connect(&self.0).ok()?;
        let timeout = Some(Duration::from_millis(100));
        socket.set_read_timeout(timeout).ok()?;
        socket.set_write_timeout(timeout).ok()?;
        let mut header = [0; 14];
        header[..6].copy_from_slice(b"i3-ipc");
        header[10..].copy_from_slice(&TREE.to_ne_bytes());
        socket.write_all(&header).ok()?;
        Self::read_pid(socket)
    }

    fn read_pid(mut stream: impl Read) -> Option<u32> {
        let mut header = [0; 14];
        stream.read_exact(&mut header).ok()?;
        if &header[..6] != b"i3-ipc" || header[10..] != TREE.to_ne_bytes() {
            return None;
        }
        let size = u32::from_ne_bytes(header[6..10].try_into().ok()?) as usize;
        if !(1..=LIMIT).contains(&size) {
            return None;
        }
        let mut reply = vec![0; size];
        stream.read_exact(&mut reply).ok()?;
        serde_json::from_slice::<Node>(&reply).ok()?.focused_pid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_focused_client_in_a_complete_tree_can_start_play() {
        let reply = |body: &[u8]| {
            let mut data = b"i3-ipc".to_vec();
            data.extend_from_slice(&(body.len() as u32).to_ne_bytes());
            data.extend_from_slice(&TREE.to_ne_bytes());
            data.extend_from_slice(body);
            data
        };
        let mut result =
            reply(br#"{"nodes":[{"pid":8},{"floating_nodes":[{"pid":22,"focused":true}]}]}"#);
        assert_eq!(Display::read_pid(&result[..]), Some(22));
        assert_eq!(Display::read_pid(&result[..result.len() - 1]), None);
        result[6..10].copy_from_slice(&(LIMIT as u32 + 1).to_ne_bytes());
        assert_eq!(Display::read_pid(&result[..]), None);
        for json in [
            r#"{"pid":9,"focused":false}"#,
            r#"{"focused":true,"pid":0}"#,
            "{}",
        ] {
            assert_eq!(Display::read_pid(&reply(json.as_bytes())[..]), None);
        }
    }
}

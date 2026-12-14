//! A record of the actual Win32 key and mouse events without OS injection.
use super::{INPUT_KEYBOARD, INPUT_MOUSE, Input, WinSender};
use std::{fs::OpenOptions, io::Write, path::PathBuf};

pub(super) struct Win32Sender;

impl WinSender for Win32Sender {
    fn send(&mut self, inputs: &[Input]) -> (u32, u32) {
        let dir =
            PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").expect("missing test directory"));
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("desktop"))
            .unwrap();
        for input in inputs {
            // SAFETY: Read only the union member indicated by the Win32 event tag.
            let row = match input.type_ {
                INPUT_KEYBOARD => {
                    let key = unsafe { input.u.ki };
                    format!("key {} {}\n", key.w_vk, key.dw_flags)
                }
                INPUT_MOUSE => {
                    let m = unsafe { input.u.mi };
                    format!("mouse {} {} {} {}\n", m.dx, m.dy, m.dw_flags, m.mouse_data)
                }
                _ => panic!("unexpected desktop event"),
            };
            log.write_all(row.as_bytes()).unwrap();
        }
        (inputs.len() as u32, 0)
    }
}

//! Only this adapter calls the operating system. A private desktop check
//! substitutes a recorder here, after encoding and before any OS input.
use super::{Input, WinSender};

#[link(name = "user32")]
unsafe extern "system" {
    fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(dw_err_code: u32);
}

pub(super) struct Win32Sender;

impl WinSender for Win32Sender {
    fn send(&mut self, inputs: &[Input]) -> (u32, u32) {
        if inputs.is_empty() {
            return (0, 0);
        }
        let count = inputs.len() as u32;
        unsafe {
            SetLastError(0);
            let sent = SendInput(count, inputs.as_ptr(), size_of::<Input>() as i32);
            let err = if sent == count { 0 } else { GetLastError() };
            (sent, err)
        }
    }
}

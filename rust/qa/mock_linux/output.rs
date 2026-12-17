//! An isolated sink for the desktop handoff tests. No /dev devices needed.
use std::{fs::File, io::Write, path::PathBuf};

pub struct Output {
    log: File,
    pending: Option<u64>,
    last: Option<u64>,
}

impl Output {
    pub fn new(slot: usize) -> Result<Self, String> {
        let root = PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").unwrap());
        let log = File::options()
            .create(true)
            .append(true)
            .open(root.join(format!("pad-{slot}")))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            log,
            pending: Some(0),
            last: None,
        })
    }
    pub fn ready(&self) -> bool {
        self.pending.is_none()
    }
    pub fn publish(&mut self) -> Result<(), String> {
        if let Some(buttons) = self.pending.take() {
            self.submit(buttons, [0; 6])?;
        }
        Ok(())
    }
    pub fn submit(&mut self, buttons: u64, _: [i16; 6]) -> Result<(), String> {
        if let Some(current) = &mut self.pending {
            *current = buttons;
            return Ok(());
        }
        if self.last != Some(buttons) {
            writeln!(&mut self.log, "{buttons}").map_err(|e| e.to_string())?;
            self.last = Some(buttons);
        }
        Ok(())
    }
    pub fn feedback(&mut self) -> Option<(u16, u16)> {
        None
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.submit(0, [0; 6]);
    }
}

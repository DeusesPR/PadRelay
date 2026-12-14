//! Private QA build only. Hand the real Xbox server to a test client instead
//! of opening a driver handle. The endpoint still waits for a valid import.
use super::CancelToken;
use std::{fs::OpenOptions, io::Write, path::PathBuf, sync::Arc};

pub(super) fn query_vhci_interface_path() -> Result<Vec<u16>, String> {
    Ok(vec![])
}

pub(super) fn attach_vhci(port: u16, bus: &str, _: &Arc<CancelToken>) -> Result<i32, String> {
    let path = PathBuf::from(std::env::var_os("PADRELAY_QA_DIR").ok_or("missing test directory")?);
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path.join("attached"))
        .map_err(|e| e.to_string())?;
    log.write_all(format!("{port} {bus}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(1)
}

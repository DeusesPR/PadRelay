//! Export the same original controller melodies heard in Find controller.
//! cargo run --locked --no-default-features --example chimes -- DIRECTORY
use padrelay::locator::Tone;
use std::{fs, io::Write, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(
        args.next()
            .filter(|_| args.len() == 0)
            .ok_or("Choose one new output folder.")?,
    );
    fs::create_dir(&dir)?;
    for tone in Tone::ALL {
        if let Some(bytes) = tone.melody() {
            let path = dir.join(format!("{}.wav", tone.title()));
            fs::File::create_new(&path)?.write_all(&bytes)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}

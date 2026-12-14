use super::{document::Document, edit, options::Args};
use std::io::{self, BufRead, Write};

/// Accept spaces in quoted profile/set names. Never evaluate commands or
/// expand environment variables from terminal input.
fn words(s: &str) -> Result<Vec<String>, String> {
    let mut parts = vec![];
    let mut current = String::new();
    let mut quote = false;
    for c in s.chars() {
        match c {
            '"' => quote = !quote,
            c if c.is_whitespace() && !quote => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(c),
        }
    }
    if quote {
        return Err("Close the double quote around the name.".into());
    }
    if !current.is_empty() {
        parts.push(current);
    }
    Ok(parts)
}

pub(super) fn line(reader: &mut impl BufRead) -> Result<Option<String>, String> {
    use io::Read;
    let mut text = String::new();
    let size = reader
        .take(16 * 1024)
        .read_line(&mut text)
        .map_err(|e| e.to_string())?;
    if size == 16 * 1024 {
        return Err("Input line exceeds 16 KiB.".into());
    }
    Ok((size != 0).then(|| text.trim().to_owned()))
}

pub(super) fn configure(mut doc: Document) -> Result<String, String> {
    let mut history = std::collections::VecDeque::new();
    eprintln!(
        "PadRelay Next · {}\nEdit with map, switch, axis or rumble. Type controls for names, show to review, undo to step back, save to finish or quit to discard.\nExample    map l4 a",
        doc.title
    );
    let mut input = io::stdin().lock();
    loop {
        eprint!(
            "{}> ",
            if history.is_empty() {
                "PadRelay"
            } else {
                "Draft"
            }
        );
        let _ = io::stderr().flush();
        let Some(command) = line(&mut input)? else {
            return Ok("No changes saved.\n".into());
        };
        match command.as_str() {
            "" => continue,
            "help" | "?" => {
                eprint!("{}", super::HELP);
                continue;
            }
            "controls" => {
                eprint!("{}", super::controls());
                continue;
            }
            "show" => {
                eprintln!("{}", doc.show()?);
                continue;
            }
            "quit" | "exit" | "cancel" => return Ok("No changes saved.\n".into()),
            "save" => {
                doc.save()?;
                return Ok("Controls saved.\n".into());
            }
            "undo" => {
                if let Some(previous) = history.pop_back() {
                    doc.revert(previous);
                } else {
                    eprintln!("Nothing to undo.")
                }
                continue;
            }
            _ => {}
        }
        let before = doc.draft();
        match words(&command)
            .and_then(|v| Args::parse(v.into_iter()))
            .and_then(|a| {
                if a.has("game") || a.has("profile") {
                    return Err("Select the profile when starting configure.".into());
                }
                edit::apply(&mut doc, &a)
            }) {
            Ok(()) => {
                if history.len() == 16 {
                    history.pop_front();
                }
                history.push_back(before);
                eprintln!("Draft updated.");
            }
            Err(error) => {
                doc.revert(before);
                eprintln!("{error}");
            }
        }
    }
}

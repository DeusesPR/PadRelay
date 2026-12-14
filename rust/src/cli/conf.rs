//! Edit only the requested keys of a legacy Linux profile. Re-parse the
//! complete file before publishing. Preserve comments, dormant bindings,
//! optional thresholds and fields unrelated to the change.
fn key(name: &str) -> String {
    let s = name.trim().to_ascii_lowercase();
    match s.as_str() {
        "steam" => "guide".into(),
        "qam" => "quick".into(),
        "view" => "back".into(),
        "menu" => "start".into(),
        "hold" => "trigger".into(),
        "rumble-scale" => "rumble_scale".into(),
        "hold-ms" => "hold_ms".into(),
        "invert-x" => "invert_x".into(),
        "invert-y" => "invert_y".into(),
        "soft" | "soft-threshold" => "soft_threshold".into(),
        _ => s,
    }
}

pub(super) fn edit(
    text: &str,
    section: &str,
    updates: &[(&str, String)],
) -> Result<String, String> {
    if section.contains(['#', ';', ']', '[', '\r', '\n'])
        || updates
            .iter()
            .any(|(_, v)| v.contains(['#', ';', '\r', '\n']))
    {
        return Err("Choose a name without Linux profile delimiters.".into());
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result = String::with_capacity(text.len() + 128);
    let mut inside = false;
    let mut insertion = None;
    for line in text.split_inclusive('\n') {
        let (body, comment) = line.split_at(line.find(['#', ';']).unwrap_or(line.len()));
        let value = body.trim();
        if let Some(header) = value.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            if inside {
                insertion = Some(result.len());
            }
            inside = header.trim().eq_ignore_ascii_case(section);
        } else if inside && let Some((name, _)) = value.split_once('=') {
            let name = key(name);
            if updates.iter().any(|(k, _)| *k == name) {
                if !comment.is_empty() {
                    result.push_str(comment);
                }
                continue;
            }
        }
        result.push_str(line);
    }
    if !result.is_empty() && !result.ends_with('\n') {
        result.push_str(newline);
    }
    if inside {
        insertion = Some(result.len());
    }
    if insertion.is_none() {
        result.push_str(&format!("{newline}[{section}]{newline}"));
    }
    let mut changes = String::new();
    for (k, v) in updates {
        if !v.is_empty() {
            changes.push_str(&format!("{k} = {v}{newline}"));
        }
    }
    result.insert_str(insertion.unwrap_or(result.len()), &changes);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_aliases_and_keep_unrelated_comments_and_crlf() {
        let before = "[Buttons]\r\nsteam = a # mine\r\nb = a\r\n[buttons]\r\nguide = b\r\n[set.Play]\r\nguide = y";
        let after = edit(before, "buttons", &[("guide", "x".into())]).unwrap();
        assert!(!after.contains("steam ="));
        assert_eq!(after.matches("guide =").count(), 2);
        assert!(after.contains("# mine\r\nb = a\r\n"));
        assert!(after.contains("guide = x\r\n[set.Play]"));
        assert!(after.contains("guide = y"));
        assert!(edit(before, "set.x]\n[buttons", &[]).is_err());
    }
}

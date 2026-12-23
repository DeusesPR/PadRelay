//! Human-readable control names, modes and shortcuts shared by the editor,
//! terminal and file review. Stable wire names live in layout and actions.
use crate::{
    actions::LABELS as OUTPUT,
    engine::{Binding, Mode},
    layout::Shortcut,
};

pub const NAMES: [&str; 48] = [
    "A",
    "B",
    "X",
    "Y",
    "L1",
    "R1",
    "LS",
    "RS",
    "View",
    "Menu",
    "Steam",
    "↑",
    "↓",
    "←",
    "→",
    "R4",
    "L4",
    "R5",
    "L5",
    "Quick",
    "R pad",
    "L pad",
    "L2",
    "R2",
    "L2 soft",
    "R2 soft",
    "LS touch",
    "RS touch",
    "Left grip",
    "Right grip",
    "L pad touch",
    "R pad touch",
    "L pad up",
    "L pad down",
    "L pad left",
    "L pad right",
    "R pad up",
    "R pad down",
    "R pad left",
    "R pad right",
    "LS up",
    "LS down",
    "LS left",
    "LS right",
    "RS up",
    "RS down",
    "RS left",
    "RS right",
];
pub const MODES: [Mode; 10] = [
    Mode::Held,
    Mode::Toggle,
    Mode::Rapid,
    Mode::RapidToggle,
    Mode::Tap,
    Mode::Long,
    Mode::Double,
    Mode::Press,
    Mode::Release,
    Mode::PressRelease,
];
pub fn binding_text(b: Binding) -> String {
    let mut s = OUTPUT[b.output as usize].to_string();
    if b.also != 0 {
        s.push_str(" + ");
        s.push_str(OUTPUT[b.also as usize]);
    }
    match b.mode {
        Mode::Held => {}
        Mode::Toggle => s.push_str(" · Toggle"),
        Mode::Rapid | Mode::RapidToggle => {
            let label = if b.mode == Mode::RapidToggle {
                "Rapid toggle"
            } else {
                "Rapid"
            };
            s.push_str(&format!(
                " · {label} {}/s",
                if b.rate == 0 { 10 } else { b.rate }
            ));
        }
        Mode::Tap | Mode::Long | Mode::Double => {
            let delay = if b.delay_ms == 0 { 250 } else { b.delay_ms };
            s.push_str(&format!(
                " · {} {delay} ms",
                MODE_NAMES[MODES.iter().position(|m| *m == b.mode).unwrap()]
            ));
        }
        _ => s.push_str(&format!(
            " · {}",
            MODE_NAMES[MODES.iter().position(|m| *m == b.mode).unwrap()]
        )),
    }
    s
}

pub const MODE_NAMES: [&str; 10] = [
    "Normal press",
    "Toggle",
    "Rapid",
    "Rapid toggle",
    "Tap",
    "Long press",
    "Double press",
    "On press",
    "On release",
    "On press and release",
];

pub fn shortcut_buttons(s: Shortcut) -> String {
    match s.second {
        Some(n) => format!("{} + {}", NAMES[s.source], NAMES[n]),
        None => NAMES[s.source].to_owned(),
    }
}

pub fn switch_text(s: Shortcut, name: &str) -> String {
    let buttons = shortcut_buttons(s);
    let delay = if s.hold_ms > 0 {
        format!(" for {} ms", s.hold_ms)
    } else {
        String::new()
    };
    if s.toggle {
        format!(
            "{} {buttons}{delay} to toggle {name}",
            if s.hold_ms > 0 { "Hold" } else { "Press" }
        )
    } else if s.hold_ms > 0 {
        format!("Hold {buttons}{delay} to use {name} while held")
    } else {
        format!("Hold {buttons} for {name}")
    }
}

pub fn control_name(id: usize) -> &'static str {
    match id {
        4 => "Left bumper",
        5 => "Right bumper",
        6 => "Left stick",
        7 => "Right stick",
        11 => "D-pad up",
        12 => "D-pad down",
        13 => "D-pad left",
        14 => "D-pad right",
        15 => "Right paddle R4",
        16 => "Left paddle L4",
        17 => "Right paddle R5",
        18 => "Left paddle L5",
        20 => "Right trackpad",
        21 => "Left trackpad",
        22 => "Left trigger",
        23 => "Right trigger",
        24 => "L2 soft pull",
        25 => "R2 soft pull",
        _ => NAMES.get(id).copied().unwrap_or("Unknown control"),
    }
}

/// How long ago something happened, for a player rather than a log.
pub fn age(seconds: u64) -> String {
    let (n, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::{age, switch_text};
    use crate::layout::Shortcut;

    #[test]
    fn switch_text_clarifies_toggle_vs_while_held_and_delay() {
        let base = Shortcut {
            source: 10, // Steam
            second: None,
            toggle: false,
            hold_ms: 0,
        };
        assert_eq!(switch_text(base, "Custom"), "Hold Steam for Custom");
        assert_eq!(
            switch_text(
                Shortcut {
                    hold_ms: 1000,
                    ..base
                },
                "Custom"
            ),
            "Hold Steam for 1000 ms to use Custom while held"
        );
        assert_eq!(
            switch_text(
                Shortcut {
                    toggle: true,
                    ..base
                },
                "Custom"
            ),
            "Press Steam to toggle Custom"
        );
        assert_eq!(
            switch_text(
                Shortcut {
                    toggle: true,
                    hold_ms: 1000,
                    ..base
                },
                "Custom"
            ),
            "Hold Steam for 1000 ms to toggle Custom"
        );
    }

    #[test]
    fn ages_read_naturally() {
        for (seconds, text) in [
            (0, "just now"),
            (59, "just now"),
            (60, "1 minute ago"),
            (3599, "59 minutes ago"),
            (3600, "1 hour ago"),
            (86_399, "23 hours ago"),
            (86_400, "1 day ago"),
            (200_000, "2 days ago"),
        ] {
            assert_eq!(age(seconds), text);
        }
    }
}

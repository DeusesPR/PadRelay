//! Human-readable control names, modes and shortcuts shared by the editor,
//! terminal and file review. Stable wire names live in layout and actions.
use crate::{
    actions,
    engine::{Binding, Mode},
    layout::Shortcut,
};

/// Every single input. A stick, a trackpad and a trigger have more than one.
pub const NAMES: [&str; 48] = [
    "A",
    "B",
    "X",
    "Y",
    "L1",
    "R1",
    "Left stick click",
    "Right stick click",
    "View",
    "Menu",
    "Steam",
    "D-pad up",
    "D-pad down",
    "D-pad left",
    "D-pad right",
    "R4",
    "L4",
    "R5",
    "L5",
    "Quick",
    "Right trackpad click",
    "Left trackpad click",
    "L2 full pull",
    "R2 full pull",
    "L2 soft pull",
    "R2 soft pull",
    "Left stick touch",
    "Right stick touch",
    "Left grip",
    "Right grip",
    "Left trackpad touch",
    "Right trackpad touch",
    "Left trackpad up",
    "Left trackpad down",
    "Left trackpad left",
    "Left trackpad right",
    "Right trackpad up",
    "Right trackpad down",
    "Right trackpad left",
    "Right trackpad right",
    "Left stick up",
    "Left stick down",
    "Left stick left",
    "Left stick right",
    "Right stick up",
    "Right stick down",
    "Right stick left",
    "Right stick right",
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
/// What one press can do, in a word or two. The full list in `actions` also
/// says which device each name belongs to.
pub fn plain(id: u8) -> &'static str {
    match id {
        0 => "Off",
        7 => "LS click",
        8 => "RS click",
        11 => "Xbox Guide",
        12 => "↑",
        13 => "↓",
        14 => "←",
        15 => "→",
        actions::EDITOR => "Open PadRelay",
        19 => "Left click",
        20 => "Right click",
        21 => "Middle click",
        22 => "Back",
        23 => "Forward",
        24 => "Scroll up",
        25 => "Scroll down",
        31 => "Shift",
        33 => "Ctrl",
        35 => "Alt",
        37 => "Up arrow",
        38 => "Down arrow",
        39 => "Left arrow",
        40 => "Right arrow",
        139 => "Win",
        141 => "Mute",
        142 => "Volume down",
        143 => "Volume up",
        144 => "Next track",
        145 => "Previous track",
        146 => "Stop",
        147 => "Play or pause",
        actions::TOGGLE_OSK => "On-screen keyboard",
        actions::OPEN_BIG_PICTURE => "Steam Big Picture",
        _ => {
            let full = actions::LABELS[id as usize];
            full.strip_prefix("Xbox ")
                .or_else(|| full.strip_prefix("Key "))
                .unwrap_or(full)
        }
    }
}

const fn modifier(id: u8) -> bool {
    matches!(id, 31..=36 | 139 | 140)
}

/// The keys and buttons of a press together, such as "Ctrl + C".
pub fn output_text(output: u8, also: u8) -> String {
    let combined = also != 0 && (modifier(output) || modifier(also));
    let name = |id: u8| {
        let text = plain(id);
        // Alone, the A key and the A button would look the same.
        if !combined && actions::is_keyboard(id) && (text.chars().count() == 1 || text == "Menu") {
            format!("{text} key")
        } else {
            text.to_owned()
        }
    };
    match (output, also) {
        (n, 0) => name(n),
        (a, b) if modifier(b) && !modifier(a) => format!("{} + {}", name(b), name(a)),
        (a, b) => format!("{} + {}", name(a), name(b)),
    }
}

fn mode_name(b: Binding) -> String {
    MODE_NAMES[MODES.iter().position(|m| *m == b.mode).unwrap()].to_lowercase()
}

/// What a press does, without its exact timing.
pub fn binding_name(b: Binding) -> String {
    let text = match (b.output, b.also) {
        actions::STEAM_OVERLAY => "Steam Overlay".into(),
        actions::GAME_BAR => "Xbox Game Bar".into(),
        _ => output_text(b.output, b.also),
    };
    if b.output == 0 || b.mode == Mode::Held {
        text
    } else {
        format!("{text}, {}", mode_name(b))
    }
}

pub fn binding_text(b: Binding) -> String {
    let text = binding_name(b);
    match b.mode {
        _ if b.output == 0 => text,
        Mode::Rapid | Mode::RapidToggle => {
            format!("{text} {}/s", if b.rate == 0 { 10 } else { b.rate })
        }
        Mode::Tap | Mode::Long | Mode::Double => {
            let delay = if b.delay_ms == 0 { 250 } else { b.delay_ms };
            format!("{text} {delay} ms")
        }
        _ => text,
    }
}

pub const MODE_NAMES: [&str; 10] = [
    "Normal",
    "Toggle",
    "Turbo",
    "Turbo toggle",
    "Quick tap",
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

/// A whole control. Its click, touch and movement are parts of it.
pub fn control_name(id: usize) -> &'static str {
    match id {
        6 => "Left stick",
        7 => "Right stick",
        20 => "Right trackpad",
        21 => "Left trackpad",
        22 => "L2",
        23 => "R2",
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
    use super::*;

    #[test]
    fn a_press_reads_like_a_player_would_say_it() {
        let id = |name: &str| actions::index(name).unwrap();
        let text = |output: &str, also: &str| output_text(id(output), id(also));
        assert_eq!(text("a", ""), "A");
        assert_eq!(text("key-65", ""), "A key");
        assert_eq!(text("key-65", "key-162"), "Ctrl + A");
        assert_eq!(text("key-160", "key-162"), "Shift + Ctrl");
        assert_eq!(text("a", "key-66"), "A + B key");
        assert_eq!(text("key-13", ""), "Enter");
        assert_eq!(text("start", ""), "Menu");
        assert_eq!(text("key-93", ""), "Menu key");
        assert_eq!(text("", ""), "Off");
        for (n, label) in actions::LABELS.iter().enumerate() {
            assert!(!plain(n as u8).is_empty(), "{label}");
        }
        let turbo = Binding {
            output: 3,
            mode: Mode::Rapid,
            rate: 12,
            ..Default::default()
        };
        assert_eq!(binding_name(turbo), "X, turbo");
        assert_eq!(binding_text(turbo), "X, turbo 12/s");
        let long = Binding {
            output: 3,
            mode: Mode::Long,
            ..Default::default()
        };
        assert_eq!(binding_text(long), "X, long press 250 ms");
        assert_eq!(binding_text(Binding { output: 0, ..turbo }), "Off");
    }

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

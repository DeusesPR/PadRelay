//! Curated, editable starter layouts for couch, desktop, and standard play.
//! All presets produce ordinary `Layout` values that users can preview, test,
//! customize freely, save to My layouts, or revert with Undo.
use super::Proposal;
use crate::{
    actions,
    axis::{Axis, Curve, Target},
    engine::{Binding, Mode},
    feedback::Cue,
    layout::{INPUTS, Layout, Shortcut},
};

struct Spec {
    slug: &'static str,
    title: &'static str,
    description: &'static str,
    build: fn() -> Layout,
}

const SPECS: [Spec; 4] = [
    Spec {
        slug: "couch-hybrid",
        title: "Couch + Xbox (Hybrid)",
        #[cfg(windows)]
        description: "Xbox 360 + Right Trackpad mouse, scroll, Alt+Tab, Start, volume, OSK & Big Picture",
        #[cfg(not(windows))]
        description: "Xbox 360 + Right Trackpad mouse, scroll, Alt+Tab, Super, volume, Play/Pause & Big Picture",
        build: couch_hybrid,
    },
    Spec {
        slug: "couch-toggle",
        title: "Couch Mode (Toggle Set)",
        description: "Pure Xbox 360 in games; tap Quick (…) to toggle full Couch Desktop & Big Picture",
        build: couch_toggle,
    },
    Spec {
        slug: "desktop",
        title: "Desktop & Media Remote",
        #[cfg(windows)]
        description: "Trackpad mouse, scroll, arrows, volume, media keys, OSK & Steam Big Picture",
        #[cfg(not(windows))]
        description: "Trackpad mouse, scroll, arrows, volume, media keys & Steam Big Picture",
        build: desktop_remote,
    },
    Spec {
        slug: "xbox",
        title: "Xbox 360 (Stock)",
        description: "Clean 1:1 Xbox 360 controls with no desktop input",
        build: Layout::default,
    },
];

fn input(name: &str) -> usize {
    INPUTS
        .iter()
        .position(|&item| item == name)
        .expect("valid preset input")
}

fn action(name: &str) -> u8 {
    actions::index(name).expect("valid preset action")
}

fn bind(layout: &mut Layout, layer: usize, source: &str, output: &str) {
    layout.assign_action(
        layer,
        input(source),
        Binding {
            output: action(output),
            ..Binding::default()
        },
    );
}

fn bind_pair(layout: &mut Layout, layer: usize, source: &str, output: &str, also: &str) {
    layout.assign_action(
        layer,
        input(source),
        Binding {
            output: action(output),
            also: action(also),
            ..Binding::default()
        },
    );
}

fn bind_rapid(layout: &mut Layout, layer: usize, source: &str, output: &str, rate: u8) {
    layout.assign_action(
        layer,
        input(source),
        Binding {
            output: action(output),
            mode: Mode::Rapid,
            rate,
            ..Binding::default()
        },
    );
}

fn set_mouse_pad(layout: &mut Layout, layer: usize) {
    layout
        .set_axis(
            layer,
            5,
            Axis {
                target: Target::Mouse,
                deadzone: 4,
                sensitivity: 100,
                curve: Curve::Linear,
                ..Axis::stock(5)
            },
        )
        .expect("valid right pad mouse");
}

fn set_scroll_pad(layout: &mut Layout, layer: usize) {
    layout
        .set_axis(
            layer,
            4,
            Axis {
                target: Target::DPad,
                ..Axis::stock(4)
            },
        )
        .expect("valid left pad dpad");
    bind_rapid(layout, layer, "lpad-up", "wheel-up", 8);
    bind_rapid(layout, layer, "lpad-down", "wheel-down", 8);
    bind(layout, layer, "lpad-left", "mouse-back");
    bind(layout, layer, "lpad-right", "mouse-forward");
}

fn apply_desktop_controls(layout: &mut Layout, layer: usize) {
    set_mouse_pad(layout, layer);
    bind(layout, layer, "rpad-click", "mouse-left");
    bind(layout, layer, "rt", "mouse-left");
    bind(layout, layer, "lpad-click", "mouse-right");
    bind(layout, layer, "lt", "mouse-right");
    set_scroll_pad(layout, layer);

    bind(layout, layer, "up", "key-38");
    bind(layout, layer, "down", "key-40");
    bind(layout, layer, "left", "key-37");
    bind(layout, layer, "right", "key-39");

    bind(layout, layer, "a", "key-13");
    bind(layout, layer, "b", "key-27");
    bind(layout, layer, "x", "key-32");
    bind(layout, layer, "y", "key-8");

    bind_pair(layout, layer, "lb", "key-164", "key-9");
    bind(layout, layer, "rb", "key-91");
    bind_pair(layout, layer, "back", "key-164", "key-115");
    bind(layout, layer, "start", "key-173");

    bind(layout, layer, "l4", "key-174");
    bind(layout, layer, "r4", "key-175");
    bind(layout, layer, "l5", "key-179");
    #[cfg(windows)]
    bind(layout, layer, "r5", "toggle-osk");
    #[cfg(not(windows))]
    bind(layout, layer, "r5", "key-176");
    bind(layout, layer, "guide", "open-big-picture");
}

/// Keep a stock All games profile usable after a controller unlock. Only
/// otherwise unused inputs are assigned, so A, triggers and Guide remain Xbox.
#[cfg(windows)]
pub(crate) fn enable_stock_pointer(layout: &mut Layout) {
    if *layout != Layout::default() {
        return;
    }
    set_mouse_pad(layout, 0);
    bind(layout, 0, "rpad-click", "mouse-left");
    bind(layout, 0, "r4", "mouse-left");
    bind(layout, 0, "lpad-click", "mouse-right");
    bind(layout, 0, "quick", "toggle-osk");
    set_scroll_pad(layout, 0);
}

/// Move, point, click, scroll and go back in PadRelay's own window. Everything
/// else keeps its Xbox output, which the editor's pointer never sends. X stands
/// in for A after a D-pad press.
pub(crate) fn editor_pointer() -> Layout {
    let mut layout = Layout::default();
    set_mouse_pad(&mut layout, 0);
    // Both trigger stages, so a full pull holds and drags instead of tapping.
    for source in ["rpad-click", "a", "rt", "rt-soft"] {
        bind(&mut layout, 0, source, "mouse-left");
    }
    for (source, key) in [
        ("up", "key-38"),
        ("down", "key-40"),
        ("left", "key-37"),
        ("right", "key-39"),
        ("x", "key-13"),
        ("b", "key-27"),
    ] {
        bind(&mut layout, 0, source, key);
    }
    set_scroll_pad(&mut layout, 0);
    // A sideways slip while scrolling must not act as Back.
    for side in ["lpad-left", "lpad-right"] {
        layout.assign_action(0, input(side), Binding::default());
    }
    #[cfg(windows)]
    bind(&mut layout, 0, "quick", "toggle-osk");
    layout
}

fn couch_hybrid() -> Layout {
    let mut layout = Layout::default();
    set_mouse_pad(&mut layout, 0);
    bind(&mut layout, 0, "rpad-click", "mouse-left");
    bind(&mut layout, 0, "lpad-click", "mouse-right");
    set_scroll_pad(&mut layout, 0);
    bind_pair(&mut layout, 0, "l4", "key-164", "key-9");
    bind(&mut layout, 0, "r4", "key-91");
    bind(&mut layout, 0, "l5", "key-174");
    bind(&mut layout, 0, "r5", "key-175");
    #[cfg(windows)]
    bind(&mut layout, 0, "quick", "toggle-osk");
    #[cfg(not(windows))]
    bind(&mut layout, 0, "quick", "key-179");
    bind(&mut layout, 0, "guide", "open-big-picture");
    layout
}

fn couch_toggle() -> Layout {
    let mut layout = Layout::default();
    let layer = layout
        .configure_set(
            None,
            "Couch Desktop",
            Shortcut {
                source: input("quick"),
                second: None,
                toggle: true,
                hold_ms: 0,
            },
        )
        .expect("valid couch desktop set");
    layout
        .set_cue(
            layer,
            Cue {
                vibration: crate::feedback::encode_vibration(2, 5),
                pulse_ms: 60,
                ..Cue::default()
            },
        )
        .expect("valid couch cue");
    apply_desktop_controls(&mut layout, layer);
    layout
}

fn desktop_remote() -> Layout {
    let mut layout = Layout::default();
    apply_desktop_controls(&mut layout, 0);
    layout
}

fn to_proposal(spec: &Spec) -> Proposal {
    let mut proposal = Proposal::copy(spec.title, &(spec.build)());
    proposal.description = Some(spec.description.to_owned());
    proposal
}

/// Returns `(slug, title, description)` for all built-in starter presets.
pub fn preset_catalog() -> Vec<(&'static str, &'static str, &'static str)> {
    SPECS
        .iter()
        .map(|s| (s.slug, s.title, s.description))
        .collect()
}

/// Returns all built-in starter presets ready for review and editing.
pub fn presets() -> Vec<Proposal> {
    SPECS.iter().map(to_proposal).collect()
}

/// Finds a built-in starter preset by slug (case-insensitive) or display title.
pub fn preset_by_name(name: &str) -> Option<Proposal> {
    let needle = name.trim();
    SPECS
        .iter()
        .find(|s| s.slug.eq_ignore_ascii_case(needle) || s.title.eq_ignore_ascii_case(needle))
        .map(to_proposal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::Frame, layout::EXTENDED_FORMAT, runtime::Mapper};

    #[test]
    fn all_presets_round_trip_and_downgrade_cleanly() {
        let all = presets();
        assert_eq!(all.len(), 4);
        for spec in &SPECS {
            let p = preset_by_name(spec.slug).unwrap();
            assert_eq!(preset_by_name(spec.title).unwrap().title, spec.title);
            assert!(p.description.is_some());

            let wire = p
                .layout
                .portable_json(p.title.clone(), Default::default())
                .unwrap();
            if spec.slug != "xbox" {
                assert!(wire.contains(EXTENDED_FORMAT), "{}", spec.slug);
            }
            let decoded = Layout::decode_exchange(wire.as_bytes()).unwrap().layout;
            assert_eq!(decoded, p.layout, "{}", spec.slug);

            let legacy = p.layout.for_earlier_versions();
            assert!(!legacy.has_v2_actions(), "{}", spec.slug);
            let legacy_wire = legacy
                .portable_json(p.title.clone(), Default::default())
                .unwrap();
            assert!(
                Layout::decode(legacy_wire.as_bytes()).is_ok(),
                "{}",
                spec.slug
            );
        }
        let hybrid = preset_by_name("couch-hybrid").unwrap().layout;
        assert!(hybrid.uses_desktop());
        assert!(hybrid.uses_big_picture());
        let mut mapper = Mapper::from_layout(&hybrid);
        let big_pic = mapper.update(&Frame::default(), 1 << input("guide"), 10);
        assert!(big_pic.actions.contains(actions::OPEN_BIG_PICTURE));
        assert_eq!(big_pic.buttons, 0);
        assert!(
            preset_by_name("couch-toggle")
                .unwrap()
                .layout
                .uses_big_picture()
        );
        assert!(preset_by_name("desktop").unwrap().layout.uses_big_picture());
        assert!(!preset_by_name("xbox").unwrap().layout.uses_desktop());
        assert!(!preset_by_name("xbox").unwrap().layout.uses_big_picture());
    }

    #[test]
    fn couch_toggle_switches_between_xbox_and_desktop_remote() {
        let layout = preset_by_name("couch-toggle").unwrap().layout;
        let mut mapper = Mapper::from_layout(&layout);

        // Base layer stays pure Xbox 360.
        let s0 = mapper.update(&Frame::default(), 1 << input("a"), 10);
        assert_eq!(s0.layer, 0);
        assert_eq!(s0.buttons, 1 << 1);
        assert!(s0.actions.desktop().keys == [0; 4]);
        mapper.update(&Frame::default(), 0, 20);

        // Tap Quick (...) to toggle into Couch Desktop set.
        let quick = 1 << input("quick");
        assert_eq!(mapper.update(&Frame::default(), quick, 30).layer, 1);
        assert_eq!(mapper.update(&Frame::default(), 0, 40).layer, 1);

        // A sends Enter (VK 13), Volume Up sends VK 175, Steam emits open-big-picture.
        let enter = mapper.update(&Frame::default(), 1 << input("a"), 50);
        assert_eq!(enter.buttons, 0);
        assert_eq!(enter.actions.desktop().keys[0] & (1 << 13), 1 << 13);
        let vol_up = mapper.update(&Frame::default(), 1 << input("r4"), 60);
        assert!(vol_up.actions.contains(action("key-175")));
        let big_pic = mapper.update(&Frame::default(), 1 << input("guide"), 70);
        assert!(big_pic.actions.contains(actions::OPEN_BIG_PICTURE));
        // RT acts as left click with zero analog trigger output.
        let rt_click = mapper.update(
            &Frame {
                axes: [0, 0, 0, 0, 0, i16::MAX],
                ..Frame::default()
            },
            0,
            80,
        );
        assert_eq!(rt_click.axes[5], 0);
        assert_eq!(rt_click.actions.desktop().mouse & 1, 1);

        // Tap Quick (...) again to return cleanly to stock Xbox 360.
        mapper.update(&Frame::default(), quick, 90);
        assert_eq!(mapper.update(&Frame::default(), 0, 100).layer, 0);
        let back_to_a = mapper.update(&Frame::default(), 1 << input("a"), 110);
        assert_eq!(back_to_a.buttons, 1 << 1);
    }
}

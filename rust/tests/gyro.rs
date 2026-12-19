//! Exercise gyro controls through the same portable layouts used by Play.
use padrelay::{
    actions,
    axis::{
        Activation, Axis, Target,
        activation::{self, DesktopButtons},
    },
    engine::Binding,
    input::Frame,
    layout::{EXTENDED_FORMAT, FORMAT, Layout},
    runtime::Mapper,
};

#[cfg(all(target_os = "linux", feature = "editor"))]
#[test]
#[ignore = "rust/qa/gyro.py supplies a private Xvfb display with held inputs"]
fn x11_desktop_shortcut() {
    use padrelay::runtime::GyroKeys;
    use std::time::{Duration, Instant};
    let display = std::env::var("PADRELAY_QA_GYRO_DISPLAY").expect("run rust/qa/gyro.py");
    assert_eq!(std::env::var("DISPLAY").unwrap(), display);
    let keys = |ids: &str| ids.parse::<Activation>().unwrap().desktop();
    let wanted = keys("key-65+key-66+mouse-right+mouse-left+mouse-back+mouse-forward");
    let expected = keys("key-65+mouse-right+mouse-back");
    let mut reader = GyroKeys::default();
    let start = Instant::now();
    while reader.read(wanted) != expected {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "X11 shortcut missing"
        );
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(
        reader.read(DesktopButtons::default()),
        DesktopButtons::default()
    );
    assert_eq!(reader.read(keys("key-66")), DesktopButtons::default());
    // Standard buttons also work on a core X11 pointer without XI2.
    let core = keys("key-65+mouse-right+mouse-middle");
    let start = Instant::now();
    while reader.read(core) != keys("key-65+mouse-right") {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "X11 core pointer shortcut missing"
        );
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(reader.take_warning().is_none());
}

fn layout(trigger: &str) -> Layout {
    let json = serde_json::json!({
        "format": EXTENDED_FORMAT, "Profile": { "axes": { "gyro": {
            "target":"right-stick", "activation":trigger, "sensitivity":100,
            "deadzone":0, "curve":"linear"
        } } }
    });
    Layout::decode(&serde_json::to_vec(&json).unwrap()).unwrap()
}

#[test]
fn every_supported_input_can_be_added_removed_and_shared() {
    let mut all = Activation::default();
    for index in 0..activation::COUNT {
        let mut one = Activation::default();
        one.set(index, true).unwrap();
        assert!(one.includes(index));
        assert_eq!(one.to_string().parse::<Activation>().unwrap(), one);
        assert!(!activation::label(index).is_empty());
        assert_eq!(one.needs_v2(), index >= activation::MOUSE_START);
        all.set(index, true).unwrap();
    }
    assert_eq!(
        all.members().count(),
        48 + (actions::KEYBOARD_END - actions::KEYBOARD) as usize + 5
    );
    assert_eq!(all.to_string().parse::<Activation>().unwrap(), all);
    assert!(all.set(activation::COUNT, true).is_err());
    all.set_any(true);
    assert_eq!(all.to_string().parse::<Activation>().unwrap(), all);
    for i in 1..activation::COUNT {
        all.set(i, false).unwrap();
    }
    assert!(!all.any());
    all.set(0, false).unwrap();
    assert!(all.is_always());
}

#[test]
fn mixed_desktop_chords_observe_mapped_and_physical_buttons_on_this_report() {
    let mut profile = layout("a+mouse-right+key-65+key-162");
    let mut mapped = Binding::default();
    let id = |action| actions::IDS.iter().position(|&s| s == action).unwrap() as u8;
    mapped.output = id("mouse-right");
    mapped.also = id("key-65");
    profile.set_digital(0, 1, mapped);
    let mut m = Mapper::from_layout(&profile);
    let keys = |ids: &str| ids.parse::<Activation>().unwrap().desktop();
    assert_eq!(m.gyro_buttons(), keys("key-65+key-162+mouse-right"));
    // The controller's B press provides both desktop actions without OS output.
    assert!(!m.update(&turn(0, 3), 0, 0).gyro_active);
    m.set_gyro_buttons(keys("key-162"));
    let s = m.update(&turn(4, 3), 0, 4);
    assert!(s.gyro_active);
    assert!(s.actions.contains(mapped.output) && s.actions.contains(mapped.also));
    assert_eq!(s.buttons, 1 << 1);
    assert!(!m.update(&turn(8, 1), 0, 8).gyro_active);
    m.set_gyro_buttons(keys("key-65+key-162+mouse-right"));
    assert!(m.update(&turn(12, 1), 0, 12).gyro_active);
    m.set_gyro_buttons(DesktopButtons::default());
    assert!(!m.update(&turn(16, 1), 0, 16).gyro_active);
    assert_eq!(
        Mapper::from_layout(&Layout::default()).gyro_buttons(),
        DesktopButtons::default()
    );
}

#[test]
fn mapped_chord_is_available_even_without_physical_desktop_access() {
    let mut profile = layout("toggle:key-65+mouse-right");
    profile.set_digital(
        0,
        18,
        Binding {
            output: actions::IDS.iter().position(|&id| id == "key-65").unwrap() as u8,
            also: actions::MOUSE + 1,
            ..Default::default()
        },
    );
    let mut m = Mapper::from_layout(&profile);
    for (ms, buttons, want) in [
        (0, 0, false),
        (1, 1 << 18, true),
        (2, 0, true),
        (3, 1 << 18, false),
    ] {
        assert_eq!(m.update(&turn(ms, buttons), 0, ms).gyro_active, want);
    }
}

#[test]
fn invalid_or_ambiguous_shortcuts_do_not_become_always_on() {
    for invalid in [
        "lb+",
        "lb+lb",
        "toggle:",
        "hold:always",
        "lb|rb+a",
        "key-0",
        "wheel-up",
        "mouse-left||b",
        "press:a",
        "rpad-tap",
    ] {
        assert!(invalid.parse::<Activation>().is_err(), "{invalid}");
    }
    let mut doc = serde_json::json!({
        "format": FORMAT, "Profile": {"axes":{"gyro":{"target":"mouse",
            "sensitivity":100,"curve":"linear","deadzone":0,"activation":"a+b"}}}
    });
    assert!(Layout::decode(&serde_json::to_vec(&doc).unwrap()).is_err());
    doc["format"] = EXTENDED_FORMAT.into();
    assert!(Layout::decode(&serde_json::to_vec(&doc).unwrap()).is_ok());
    let invalid = Axis {
        activation: "a".parse().unwrap(),
        ..Axis::stock(0)
    };
    assert!(invalid.checked(0).is_err());
}

#[test]
fn analog_shortcut_hysteresis_rejects_repeated_crossings_near_quarter_travel() {
    let mut m = Mapper::from_layout(&layout("toggle:ls-right"));
    for (i, (x, want)) in [
        (0, false),
        (8200, true),
        (8150, true),
        (8250, true),
        (6000, true),
        (8200, false),
    ]
    .into_iter()
    .enumerate()
    {
        let ms = i as u64 * 4;
        let mut frame = turn(ms, 0);
        frame.axes[0] = x;
        assert_eq!(m.update(&frame, 0, ms).gyro_active, want, "step {i}");
    }
}

fn turn(ms: u64, buttons: u64) -> Frame {
    Frame {
        gyro: [0., -3.5, 0.],
        gyro_ns: Some((ms + 1) * 1_000_000),
        buttons,
        ..Frame::default()
    }
}

#[test]
fn shortcut_state_is_visible_before_movement_and_overlapping_inputs_do_not_retoggle() {
    let mut m = Mapper::from_layout(&layout("toggle:lb|rb"));
    for (ms, mask, expected) in [
        (0, 0, false),
        (1, 1 << 4, true),
        (2, 3 << 4, true),
        (3, 1 << 5, true),
        (4, 0, true),
        (5, 1 << 5, false),
    ] {
        let sample = m.update(
            &Frame {
                buttons: mask,
                ..Default::default()
            },
            0,
            ms,
        );
        assert_eq!(sample.gyro_enabled, expected);
        assert!(!sample.gyro_active);
        assert_eq!(sample.motion, [0, 0]);
    }
}

#[test]
fn trigger_touch_and_button_combo_does_not_steal_normal_actions() {
    let mut mapper = Mapper::from_layout(&layout("a+lt+rpad-touch"));
    let mut f = turn(0, 1);
    f.axes[4] = 27000;
    let first = mapper.update(&f, 0, 0);
    assert!(!first.gyro_active);
    f.pads[1] = Some((0.2, 0.8));
    f.gyro_ns = Some(5_000_000);
    let active = mapper.update(&f, 0, 4);
    assert!(active.gyro_active);
    assert_eq!(active.axes[2], i16::MAX);
    assert_eq!(active.axes[4], 27000);
    assert_eq!(active.buttons, 1 << 1);
    f.buttons = 0;
    assert!(!mapper.update(&f, 0, 5).gyro_active);
}

#[test]
fn soft_shortcuts_follow_physical_travel_even_after_a_full_pull() {
    for (side, trigger) in ["lt-soft", "rt-soft"].into_iter().enumerate() {
        for behavior in ["hold", "pause", "toggle"] {
            let mut l = layout(&format!("{behavior}:{trigger}"));
            l.set_binding(
                0,
                24 + side,
                Binding {
                    output: 1,
                    ..Default::default()
                },
            );
            let mut m = Mapper::from_layout(&l);
            // Soft at 15%, full at 70%, release soft below 12%. A second
            // pull goes straight to full and must count as a single press.
            for (i, (travel, held, toggle, soft_action)) in [
                (0, false, false, false),
                (4900, false, false, false),
                (5000, true, true, true),
                (16000, true, true, true),
                (32767, true, true, false),
                (32767, true, true, false),
                (16000, true, true, false),
                (4000, true, true, false),
                (3800, false, true, false),
                (0, false, true, false),
                (32767, true, false, false),
                (8000, true, false, false),
                (0, false, false, false),
            ]
            .into_iter()
            .enumerate()
            {
                let ms = i as u64 * 4;
                let mut f = turn(ms, 0);
                f.axes[4 + side] = travel;
                let s = m.update(&f, 0, ms);
                let enabled = match behavior {
                    "toggle" => toggle,
                    "pause" => !held,
                    _ => held,
                };
                assert_eq!(s.gyro_enabled, enabled, "{behavior}:{trigger} at {i}");
                assert_eq!(s.actions.contains(1), soft_action, "soft binding at {i}");
            }
        }
    }
}

#[test]
fn either_stage_stays_active_through_the_return_travel() {
    for (side, id) in ["lt-soft|lt", "rt-soft|rt"].into_iter().enumerate() {
        let mut m = Mapper::from_layout(&layout(id));
        for (i, v) in [0, 9000, 31000, 13000, 5000, 0].into_iter().enumerate() {
            let mut f = turn(i as u64, 0);
            f.axes[side + 4] = v;
            assert_eq!(m.update(&f, 0, i as u64).gyro_enabled, v != 0);
        }
    }
}

#[test]
fn toggle_is_edge_triggered_per_controller_and_survives_an_inherited_gyro() {
    let mut l = layout("toggle:lb+rb");
    l.add_layer("Photo", 16, false, 0).unwrap();
    let mut a = Mapper::from_layout(&l);
    let mut b = Mapper::from_layout(&l);
    let both = 1 << 4 | 1 << 5;
    for (i, (pressed, want)) in [
        (0, false),
        (1 << 4, false),
        (both, true),
        (both, true),
        (0, true),
        (both, false),
        (0, false),
        (both, true),
        (both | 1 << 16, true),
        (both, true),
        (0, true),
        (both, false),
    ]
    .into_iter()
    .enumerate()
    {
        let ms = i as u64 * 4;
        assert_eq!(
            a.update(&turn(ms, pressed), 0, ms).gyro_active,
            want,
            "step {i}"
        );
        assert!(!b.update(&turn(ms, 0), 0, ms).gyro_active);
    }
    let mut reconnected = Mapper::from_layout(&l);
    assert!(!reconnected.update(&turn(80, 0), 0, 80).gyro_active);
}

#[test]
fn inherited_gyro_toggles_once_on_the_same_report_as_a_set_switch() {
    let l4 = 1 << 16;
    for (shortcut, buttons) in [("l4", l4), ("a", l4 | 1), ("l4+a", l4 | 1)] {
        for toggle_set in [false, true] {
            let mut l = layout(&format!("toggle:{shortcut}"));
            l.add_layer("Photo", 16, toggle_set, 0).unwrap();
            let mut m = Mapper::from_layout(&l);
            for (i, (pressed, layer, enabled)) in [
                (0, 0, false),
                (buttons, 1, true),
                (buttons, 1, true),
                (0, usize::from(toggle_set), true),
                (buttons, usize::from(!toggle_set), false),
                (0, 0, false),
            ]
            .into_iter()
            .enumerate()
            {
                let ms = i as u64 * 4;
                let s = m.update(&turn(ms, pressed), 0, ms);
                assert_eq!(
                    (s.layer, s.gyro_enabled),
                    (layer, enabled),
                    "{shortcut} toggle set={toggle_set} at {i}"
                );
            }
        }
    }
}

#[test]
fn soft_gyro_toggle_counts_fast_and_gradual_pulls_that_switch_sets() {
    for (side, name) in ["lt-soft", "rt-soft"].into_iter().enumerate() {
        for stage in [22, 24] {
            let mut l = layout(&format!("toggle:{name}"));
            l.add_layer("Aim", stage + side, false, 0).unwrap();
            let mut m = Mapper::from_layout(&l);
            for (i, (travel, enabled)) in [
                (0, false),
                (32767, true),
                (16000, true),
                (0, true),
                (32767, false),
                (0, false),
                (12000, true),
                (32767, true),
                (12000, true),
                (0, true),
            ]
            .into_iter()
            .enumerate()
            {
                let ms = i as u64 * 4;
                let mut f = turn(ms, 0);
                f.axes[4 + side] = travel;
                let s = m.update(&f, 0, ms);
                let in_set = travel == 32767 || (stage == 24 && travel > 0);
                assert_eq!(
                    (s.layer, s.gyro_enabled),
                    (usize::from(in_set), enabled),
                    "{name} switch stage {stage} at {i}"
                );
            }
        }
    }
}

#[test]
fn changing_the_shortcut_or_gyro_output_starts_with_a_fresh_toggle() {
    for (target, shortcut) in [
        (Target::LeftStick, "toggle:a"),
        (Target::RightStick, "toggle:b"),
    ] {
        let mut l = layout("toggle:a");
        l.add_layer("Photo", 16, false, 0).unwrap();
        l.set_axis(
            1,
            6,
            Axis {
                target,
                activation: shortcut.parse().unwrap(),
                ..l.axis(0, 6)
            },
        )
        .unwrap();
        let mut m = Mapper::from_layout(&l);
        assert!(m.update(&turn(0, 1), 0, 0).gyro_enabled);
        assert!(!m.update(&turn(4, 3 | (1 << 16)), 0, 4).gyro_enabled);
        assert!(!m.update(&turn(8, 3), 0, 8).gyro_enabled);
    }
}

#[test]
fn pause_on_either_button_cannot_replay_stale_mouse_motion() {
    let mut l = layout("pause:lb|rb");
    l.set_axis(
        0,
        6,
        Axis {
            target: Target::Mouse,
            ..l.axis(0, 6)
        },
    )
    .unwrap();
    let mut m = Mapper::from_layout(&l);
    for (i, (buttons, x)) in [(0, 0), (0, 7), (1 << 4, 0), (1 << 5, 0), (0, 0), (0, 7)]
        .into_iter()
        .enumerate()
    {
        let ms = i as u64 * 10;
        assert_eq!(
            m.update(&turn(ms, buttons), 0, ms).motion,
            [x, 0],
            "step {i}"
        );
    }
}

#[test]
fn movement_directions_can_activate_gyro_without_becoming_a_dpad() {
    let mut m = Mapper::from_layout(&layout("ls-right+lpad-up"));
    let mut f = turn(0, 0);
    f.axes[0] = 21000;
    f.pads[0] = Some((0.5, 0.1));
    let s = m.update(&f, 0, 0);
    assert!(s.gyro_active);
    assert_eq!(s.buttons, 0);
    assert_eq!(s.axes[0], 21000);
    f.axes[0] = 350;
    assert!(!m.update(&f, 0, 1).gyro_active);
}

#[test]
fn shared_combinations_survive_reopening_and_downgrade_safely() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shared.json");
    let l = layout("toggle:guide+l5");
    assert!(l.steam_hold_in_use());
    assert!(l.needs_v2());
    l.save(&file).unwrap();
    assert_eq!(Layout::load(&file).unwrap(), l);
    let older = l.for_earlier_versions();
    assert_eq!(older.axis(0, 6).target, Target::Off);
    assert!(!older.needs_v2());
    assert!(l.earlier_changes().iter().any(|s| s.contains("Gyro")));
    let single = layout("rpad-touch");
    let file = dir.path().join("single.json");
    single.save(&file).unwrap();
    let wire: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(wire["format"], FORMAT);
    assert_eq!(wire["Profile"]["axes"]["gyro"]["activation"], "rpad-touch");
}

#[test]
fn legacy_direction_shortcuts_follow_each_sets_effective_target() {
    for (shortcut, idx) in [
        ("ls-right", 0),
        ("rs-up", 1),
        ("lpad-left", 4),
        ("rpad-down", 5),
    ] {
        let mut l = layout(shortcut);
        assert!(l.needs_v2(), "{shortcut}");
        assert_eq!(l.for_earlier_versions().axis(0, 6).target, Target::Off);
        l.add_layer("Aim", 16, false, 0).unwrap();
        let original = l.axis(0, idx);
        let dpad = Axis {
            target: Target::DPad,
            ..original
        };
        l.set_axis(1, idx, dpad).unwrap();
        let copy = l.for_earlier_versions();
        assert_eq!(copy.axis(0, 6).target, Target::Off);
        assert_eq!(copy.axis(1, 6), l.axis(1, 6));
        assert!(!copy.needs_v2());
        l.set_axis(0, idx, dpad).unwrap();
        assert!(!l.needs_v2());
        l.set_axis(1, idx, original).unwrap();
        let copy = l.for_earlier_versions();
        assert_eq!(copy.axis(0, 6), l.axis(0, 6));
        assert_eq!(copy.axis(1, 6).target, Target::Off);
        assert!(!copy.needs_v2());
        assert!(l.earlier_changes().join(" ").contains("D-pad"));
    }
    // Older producers could write this as v1. Still accept their files.
    let old = serde_json::json!({"format": FORMAT, "Profile": {"axes": {"gyro": {
        "target":"right-stick", "activation":"ls-right", "sensitivity":100, "curve":"linear","deadzone":0
    }}}});
    assert!(
        Layout::decode(&serde_json::to_vec(&old).unwrap())
            .unwrap()
            .needs_v2()
    );
}

#[test]
fn legacy_mouse_warnings_and_disabled_gyro_do_not_change_local_settings() {
    let mut l = layout("toggle:lt-soft+a");
    l.set_axis(
        0,
        6,
        Axis {
            target: Target::Off,
            ..l.axis(0, 6)
        },
    )
    .unwrap();
    assert!(l.earlier_changes().is_empty());
    assert!(!l.needs_v2());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("inactive.json");
    l.save(&file).unwrap();
    assert!(
        Layout::load(&file)
            .unwrap()
            .axis(0, 6)
            .activation
            .is_always()
    );
    assert_eq!(l.axis(0, 6).activation, "toggle:lt-soft+a".parse().unwrap());
    l.set_axis(
        0,
        6,
        Axis {
            target: Target::Mouse,
            deadzone: 20,
            ..Axis::stock(6)
        },
    )
    .unwrap();
    assert!(!l.needs_v2());
    assert!(l.earlier_changes().join(" ").contains("stillness"));
    l.set_axis(
        0,
        5,
        Axis {
            target: Target::Mouse,
            ..Axis::stock(5)
        },
    )
    .unwrap();
    assert!(l.earlier_changes().join(" ").contains("trackpad"));
    assert_eq!(l.for_earlier_versions().axis(0, 6).deadzone, 20);
}

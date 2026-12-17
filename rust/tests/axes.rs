//! Regression fixtures use the portable schema consumed on both desktops.
use padrelay::{
    actions,
    axis::{Axis, Curve, Target},
    engine::{Binding, Mode},
    feedback::{self, Cue},
    input::Frame,
    layout::Layout,
    runtime::Mapper,
};
fn held(output: u8) -> Binding {
    Binding {
        output,
        ..Default::default()
    }
}
fn update(mapper: &mut Mapper, keys: u64, rt: i16, t: u64) -> padrelay::runtime::Sample {
    mapper.update(
        &Frame {
            buttons: keys,
            axes: [0, 0, 0, 0, 0, rt],
            ..Default::default()
        },
        0,
        t,
    )
}

#[test]
fn portable_advanced_axes_and_set_cues_roundtrip() {
    let json=br#"{"format":"padrelay-layout-1","Title":"Flight","Profile":{
        "gameRumbleReduction":25,
        "axes":{
            "left-stick":{"target":"left-stick","deadzone":15,"sensitivity":100,"curve":"linear"},
            "right-trigger":{"target":"right-trigger","deadzone":0,"sensitivity":100,"curve":"linear","threshold":70,"soft":20},
            "right-pad":{"target":"mouse","deadzone":18,"sensitivity":100,"curve":"linear"},
            "left-pad":{"target":"click-d-pad","deadzone":18,"sensitivity":100,"curve":"linear"},
            "gyro":{"target":"mouse","activation":"ls-touch","deadzone":4,"sensitivity":100,"curve":"linear"}
        },
        "bindings":{"ls-up":{"output":"x","mode":"held"},"rt-soft":{"output":"a","mode":"held"}},
        "sets":[{"name":"Aim","hold":"l5","vibration":2,"onSound":"chime","notice":1,"axes":{
            "gyro":{"target":"right-stick","activation":"lt","sensitivity":65,"deadzone":3,"curve":"precision","invertY":true}
        }}]}}"#;
    let l = Layout::decode(json).unwrap();
    assert!(l.uses_desktop());
    assert_eq!(l.reduction(), 25);
    assert_eq!(l.cue(1).unwrap().vibration, 2);
    assert_eq!(l.axis(1, 6).activation.to_string(), "lt");
    assert_eq!(l.axis(1, 6).curve, Curve::Precision);
    assert_eq!(l.digital(0, 40), held(3)); // Inactive by design.
    assert_eq!(l.digital(0, 23).output, 0);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Flight.json");
    l.save(&path).unwrap();
    assert_eq!(l, Layout::load(&path).unwrap());
    assert!(
        Layout::decode(br#"{"format":"padrelay-layout-1","Profile":{"gameRumbleReduction":51}}"#)
            .is_err()
    );
    let mut m = Mapper::from_layout(&l);
    let mut f = Frame {
        axes: [1024, -32768, 0, 0, 0, 10000],
        pads: [Some((0.5, 0.1)), None],
        ..Default::default()
    };
    let s = m.update(&f, 0, 0);
    assert_eq!(s.buttons, 1 << 1);
    assert_eq!(s.axes, [0, -32768, 0, 0, 0, 10000]);
    f.buttons = 1 << 21; // Clicked left pad.
    assert_eq!(m.update(&f, 0, 1).buttons, 1 << 1 | 1 << 12);
    f.buttons = 1 << 18;
    f.axes[4] = 30000;
    f.gyro = [3.5, 0.0, 0.0];
    let s = m.update(&f, 0, 2);
    assert_eq!(s.layer, 1);
    assert_eq!(s.axes[3], 21299);
    assert_eq!(s.axes[4], 30000);
}

#[test]
fn mixed_outputs_tuned_swaps_and_deadzone() {
    let mut l = Layout::default();
    l.set_axis(
        0,
        0,
        Axis {
            target: Target::RightStick,
            invert_y: true,
            curve: Curve::Precision,
            ..Axis::stock(0)
        },
    )
    .unwrap();
    l.set_axis(
        0,
        1,
        Axis {
            target: Target::LeftStick,
            ..Axis::stock(1)
        },
    )
    .unwrap();
    l.set_axis(
        0,
        3,
        Axis {
            target: Target::LeftTrigger,
            deadzone: 20,
            ..Axis::stock(3)
        },
    )
    .unwrap();
    l.set_axis(
        0,
        4,
        Axis {
            target: Target::RightStick,
            deadzone: 0,
            ..Axis::stock(4)
        },
    )
    .unwrap();
    let mut m = Mapper::from_layout(&l);
    let f = Frame {
        axes: [16384, -16384, -32768, 32767, 8000, 19660],
        pads: [Some((1.0, 0.5)), None],
        ..Default::default()
    };
    let s = m.update(&f, 0, 0);
    assert_eq!(s.axes, [i16::MIN, i16::MAX, i16::MAX, 8192, 16383, 0]);
    assert_eq!(s.buttons, 0);
}

#[test]
fn soft_actions_cancel_on_full_and_reset_only_when_appropriate() {
    for mode in [
        Mode::Release,
        Mode::Tap,
        Mode::Long,
        Mode::Toggle,
        Mode::RapidToggle,
    ] {
        let mut l = Layout::default();
        l.set_digital(
            0,
            25,
            Binding {
                mode,
                rate: 10,
                delay_ms: 250,
                ..held(1)
            },
        );
        l.set_digital(0, 23, held(2));
        let mut m = Mapper::from_layout(&l);
        update(&mut m, 0, 10000, 0);
        let s = update(&mut m, 0, 30000, 100);
        assert_eq!(s.buttons, 1 << 2, "{mode:?}");
        assert_eq!(s.axes[5], 30000);
        assert_eq!(update(&mut m, 0, 10000, 130).buttons, 0, "{mode:?}");
        assert_eq!(update(&mut m, 0, 0, 170).buttons, 0, "{mode:?}");
        assert_eq!(update(&mut m, 0, 0, 500).buttons, 0, "{mode:?}");
    }
    let mut l = Layout::default();
    l.set_digital(0, 25, held(1));
    l.set_digital(0, 23, held(1));
    let mut m = Mapper::from_layout(&l);
    for (t, v) in [8000, 24500, 30000, 18500, 7100].into_iter().enumerate() {
        assert_eq!(update(&mut m, 0, v, t as u64).buttons, 1 << 1);
    }
}

#[test]
fn held_view_switches_rapid_and_restores_travel_even_in_off_phase() {
    let mut l = Layout::default();
    let layer = l.add_layer("Rapid", 8, false, 0).unwrap();
    l.set_digital(layer, 25, held(17));
    l.set_digital(
        layer,
        23,
        Binding {
            mode: Mode::Rapid,
            rate: 10,
            ..held(17)
        },
    );
    let mut m = Mapper::from_layout(&l);
    assert_eq!(update(&mut m, 0, 30240, 0).axes[5], 30240);
    let s = update(&mut m, 1 << 8, 30240, 10);
    assert_eq!((s.layer, s.pulses, s.axes[5]), (1, 1, 32767));
    let s = update(&mut m, 1 << 8, 30240, 60);
    assert_eq!((s.repeating, s.axes[5]), (1 << 17, 0));
    assert!(s.visible_actions().contains(17));
    assert_eq!(update(&mut m, 0, 30240, 83).axes[5], 30240);
    assert_eq!(update(&mut m, 0, 16000, 90).axes[5], 16000);
    assert_eq!(update(&mut m, 1 << 8, 16000, 100).axes[5], 32767);
    assert_eq!(update(&mut m, 0, 16000, 110).axes[5], 16000);
}

#[test]
fn base_threshold_controls_shortcut_when_set_threshold_changes() {
    let mut l = Layout::default();
    let layer = l.add_layer("Cruise", 23, false, 0).unwrap();
    l.set_axis(
        layer,
        3,
        Axis {
            threshold: 95,
            ..Axis::stock(3)
        },
    )
    .unwrap();
    let mut m = Mapper::from_layout(&l);
    for (t, (value, expected)) in [(22000, 0), (23000, 1), (22500, 1), (30000, 1), (21500, 0)]
        .into_iter()
        .enumerate()
    {
        let s = update(&mut m, 0, value, t as u64);
        assert_eq!(s.layer, expected);
        assert_eq!(s.axes[5], if expected == 1 { 0 } else { value });
    }
}

#[test]
fn held_analog_changes_do_not_latch_or_fire_a_release_on_new_set() {
    for mode in [
        Mode::Toggle,
        Mode::RapidToggle,
        Mode::Release,
        Mode::PressRelease,
        Mode::Press,
        Mode::Tap,
    ] {
        let mut l = Layout::default();
        l.add_layer("Navigation", 8, false, 0).unwrap();
        l.set_binding(1, 43, Binding { mode, ..held(3) });
        let mut m = Mapper::from_layout(&l);
        let mut f = Frame {
            axes: [30000, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(m.update(&f, 0, 0).axes[0], 30000);
        let s = m.update(&f, 1 << 8, 50);
        assert_eq!((s.axes[0], s.buttons), (0, 0), "{mode:?}");
        f.axes[0] = 0;
        assert_eq!(m.update(&f, 1 << 8, 60).buttons, 0, "{mode:?}");
        f.axes[0] = 30000;
        let s = m.update(&f, 1 << 8, 70);
        if mode != Mode::Release && mode != Mode::Tap {
            assert_eq!(s.buttons, 1 << 3);
        }
    }
}

#[test]
fn integrated_mouse_is_relative_fractional_and_does_not_jump_between_touches() {
    let mut l = Layout::default();
    l.set_axis(
        0,
        1,
        Axis {
            target: Target::Mouse,
            ..Axis::stock(1)
        },
    )
    .unwrap();
    l.set_axis(
        0,
        4,
        Axis {
            target: Target::Mouse,
            deadzone: 0,
            ..Axis::stock(4)
        },
    )
    .unwrap();
    l.set_axis(
        0,
        6,
        Axis {
            target: Target::Mouse,
            activation: "ls-touch".parse().unwrap(),
            ..Axis::stock(6)
        },
    )
    .unwrap();
    l.set_binding(0, 26, held(actions::index("mouse-right").unwrap()));
    let mut m = Mapper::from_layout(&l);
    let mut f = Frame {
        axes: [0, 0, 8192, 0, 0, 0],
        gyro: [-3.5, 0.0, 0.0],
        ..Default::default()
    };
    assert_eq!(m.update(&f, 0, 0).motion, [0, 0]);
    assert_eq!(m.update(&f, 0, 1).motion, [0, 0]);
    assert_eq!(m.update(&f, 0, 4).motion, [1, 0]);
    f.buttons = 1 << 26;
    f.pads[0] = Some((0.5, 0.5));
    assert_eq!(m.update(&f, 0, 8).motion, [1, 0]);
    f.pads[0] = Some((0.625, 0.5));
    let s = m.update(&f, 0, 18);
    assert_eq!(s.motion, [102, 7]);
    assert_eq!(s.actions.desktop().mouse, 2);
    f.pads[0] = None;
    f.buttons = 0;
    f.axes[2] = 0;
    // Twenty ms at quarter stick travel gives five counts. The final
    // two ms before release complete the fractional count from t=18.
    assert_eq!(m.update(&f, 0, 20).motion, [1, 0]);
    assert_eq!(m.update(&f, 0, 21).motion, [0, 0]);
    f.pads[0] = Some((0.1, 0.1));
    assert_eq!(m.update(&f, 0, 22).motion, [0, 0]);
}

#[test]
fn custom_set_audio_is_explicit_and_metadata_free() {
    use std::collections::BTreeMap;
    let mut l = Layout::default();
    l.add_layer("Photo", 8, false, 0).unwrap();
    let wave = feedback::clean_wav(feedback::chime(true)).unwrap();
    let key = feedback::sound_id(&wave);
    l.set_cue(
        1,
        Cue {
            on_sound: key.clone(),
            vibration: 52,
            pulse_ms: 60,
            notice: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.json");
    l.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path).unwrap().contains(&key));
    let safe = Layout::open_exchange(&path).unwrap();
    assert!(safe.sounds.is_empty());
    assert_eq!(safe.layout.cue(1).unwrap().on_sound, "chime");
    let path = dir.path().join("with-sounds.json");
    l.save_with_sounds(&path, BTreeMap::from([(key.clone(), wave.clone())]))
        .unwrap();
    let imported = Layout::open_exchange(&path).unwrap();
    assert_eq!(imported.layout, l);
    assert_eq!(imported.sounds[&key], wave);
    assert!(
        l.save_with_sounds(
            &dir.path().join("bad.json"),
            BTreeMap::from([(key, vec![0; 44])])
        )
        .is_err()
    );
}

#[test]
fn only_new_sensor_reports_move_the_pointer_and_stale_aim_expires() {
    let mut layout = Layout::default();
    let route = |target| Axis {
        target,
        activation: Default::default(),
        deadzone: 0,
        ..Axis::stock(6)
    };
    layout.set_axis(0, 6, route(Target::Mouse)).unwrap();
    let mut mouse = Mapper::from_layout(&layout);
    layout.set_axis(0, 6, route(Target::RightStick)).unwrap();
    let mut stick = Mapper::from_layout(&layout);
    let mut f = Frame {
        gyro: [0.0, -3.5, 0.0],
        gyro_ns: Some(4_000_000),
        ..Default::default()
    };
    assert_eq!(mouse.update(&f, 0, 100).motion, [0; 2]);
    assert_eq!(stick.update(&f, 0, 100).axes[2], 32767);
    for t in 101..=180 {
        // A fresh button reading or repeated UI tick does not imply new motion.
        f.buttons ^= 1;
        assert_eq!(mouse.update(&f, 0, t).motion, [0; 2]);
        assert_eq!(
            stick.update(&f, 0, t).axes[2],
            if t < 160 { 32767 } else { 0 }
        );
    }
    f.gyro_ns = Some(14_000_000);
    assert_eq!(mouse.update(&f, 0, 181).motion, [0; 2]);
    assert_eq!(stick.update(&f, 0, 181).axes[2], 32767);
    f.gyro_ns = Some(24_000_000);
    // SDL delivered two buffered reports in one poll, 10 ms apart.
    assert_eq!(mouse.update(&f, 0, 181).motion, [7, 0]);
    assert_eq!(mouse.update(&f, 0, 182).motion, [0; 2]);
    f.gyro_ns = Some(1_600_000_000);
    assert_eq!(mouse.update(&f, 0, 183).motion, [0; 2]);
    f.gyro_ns = Some(0);
    assert_eq!(stick.update(&f, 0, 184).axes[2], 0);
    assert_eq!(mouse.update(&f, 0, 184).motion, [0; 2]);
    f.gyro_ns = Some(1_610_000_000);
    assert_eq!(mouse.update(&f, 0, 190).motion, [0; 2]);
}

#[test]
fn activating_gyro_cannot_replay_a_turn_from_before_aiming() {
    let mut layout = Layout::default();
    layout
        .set_axis(
            0,
            6,
            Axis {
                target: Target::RightStick,
                activation: "a".parse().unwrap(),
                deadzone: 0,
                ..Axis::stock(6)
            },
        )
        .unwrap();
    let mut aim = Mapper::from_layout(&layout);
    let mut f = Frame {
        gyro: [0., -3.5, 0.],
        gyro_ns: Some(4_000_000),
        ..Default::default()
    };
    assert_eq!(aim.update(&f, 0, 10).axes[2], 0);
    f.buttons = 1;
    assert_eq!(aim.update(&f, 0, 11).axes[2], 0);
    assert_eq!(aim.update(&f, 0, 12).axes[2], 0);
    f.gyro_ns = Some(8_000_000);
    assert_eq!(aim.update(&f, 0, 14).axes[2], i16::MAX);
    assert_eq!(aim.update(&f, 0, 15).axes[2], i16::MAX);
    f.buttons = 0;
    assert_eq!(aim.update(&f, 0, 16).axes[2], 0);
    f.buttons = 1;
    assert_eq!(aim.update(&f, 0, 17).axes[2], 0);
    f.gyro_ns = Some(12_000_000);
    assert_eq!(aim.update(&f, 0, 18).axes[2], i16::MAX);
    // Synthetic Test movement has no hardware timestamp and remains immediate.
    f.gyro_ns = None;
    f.gyro[1] = 3.5;
    assert_eq!(aim.update(&f, 0, 19).axes[2], i16::MIN);
}

#[test]
fn small_stick_jitter_does_not_consume_the_first_direction_when_switching() {
    for (x, y) in [(100, -80), (-24000, 0), (0, 30000)] {
        let mut layout = Layout::default();
        layout
            .set_axis(
                0,
                0,
                Axis {
                    deadzone: 10,
                    ..Axis::stock(0)
                },
            )
            .unwrap();
        layout.add_layer("Navigation", 8, false, 0).unwrap();
        layout.set_binding(
            1,
            43,
            Binding {
                mode: Mode::Toggle,
                ..held(3)
            },
        );
        let mut m = Mapper::from_layout(&layout);
        let mut f = Frame {
            axes: [x, y, 0, 0, 0, 0],
            ..Default::default()
        };
        m.update(&f, 0, 0);
        f.axes = [30000, 0, 0, 0, 0, 0];
        assert_eq!(m.update(&f, 1 << 8, 4).buttons, 1 << 3, "({x},{y})");
        f.axes = [0; 6];
        assert_eq!(m.update(&f, 1 << 8, 7).buttons, 1 << 3);
    }
}

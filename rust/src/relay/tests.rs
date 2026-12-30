use super::*;
use crate::{
    actions::index,
    engine::{Binding, Mode},
};

#[test]
fn disconnected_players_wake_for_commands_without_reordering() {
    let (tx, rx) = mpsc::sync_channel(3);
    tx.send(Control::Pause).unwrap();
    tx.send(Control::Switch([1, 2, 3, 4])).unwrap();
    tx.send(Control::Monitor(Some(2))).unwrap();
    assert!(matches!(
        wait_for_poll(&rx, [None; 4], true, || unreachable!()),
        Some(Control::Pause)
    ));
    assert!(matches!(
        wait_for_poll(&rx, [None; 4], false, || unreachable!()),
        Some(Control::Switch([1, 2, 3, 4]))
    ));
    // Polling a connected pad never takes a command out of the queue.
    let mut waited = false;
    assert!(wait_for_poll(&rx, [None, None, None, Some(7)], true, || waited = true).is_none());
    assert!(waited);
    assert!(matches!(rx.try_recv(), Ok(Control::Monitor(Some(2)))));
    drop(tx);
    assert!(wait_for_poll(&rx, [None; 4], true, || unreachable!()).is_none());
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
}

#[derive(Default)]
struct Mock {
    counters: [usize; 4],
    buttons: [u64; 4],
    axes: [[i16; 6]; 4],
    keys: Vec<DesktopState>,
    movement: [i32; 2],
    unplugged: Vec<usize>,
    pauses: usize,
}
impl Devices for Mock {
    fn send(&mut self, slot: usize, buttons: u64, axes: [i16; 6]) -> Result<(), String> {
        self.counters[slot] += 1;
        self.buttons[slot] = buttons;
        self.axes[slot] = axes;
        Ok(())
    }
    fn keys(&mut self, d: DesktopState, delta: [i32; 2]) -> Result<(), String> {
        self.movement[0] += delta[0];
        self.movement[1] += delta[1];
        self.keys.push(d);
        Ok(())
    }
    fn unplug(&mut self, slot: usize) {
        self.unplugged.push(slot);
    }
    fn pause(&mut self) -> Result<(), String> {
        self.buttons = [0; 4];
        self.axes = [[0; 6]; 4];
        self.keys.push(Default::default());
        self.pauses += 1;
        Ok(())
    }
}
fn frame(buttons: u64) -> Frame {
    Frame {
        buttons,
        ..Default::default()
    }
}
fn mock_lib() -> Library {
    let mut l = Library::default();
    l.default.layout.set_binding(
        0,
        10,
        Binding {
            output: EDITOR,
            ..Default::default()
        },
    );
    l.default.layout.set_binding(
        0,
        0,
        Binding {
            output: index("key-222").unwrap(),
            also: index("mouse-left").unwrap(),
            ..Default::default()
        },
    );
    l
}

#[test]
fn editor_pause_neutral_and_resume_without_a_new_endpoint() {
    let (mut play, mut d, library) = (Play::default(), Mock::default(), mock_lib());
    let mut frames = [Some(frame(0)); 4];
    play.select(&mut d, &library, [0; 4], &frames, [true; 4])
        .unwrap();
    let steam = 1 << 10;
    for i in 0..4 {
        play.sample(&mut d, &library, i, frame(3), 1).unwrap();
    }
    assert_eq!(d.buttons, [4; 4]);
    assert_eq!(d.keys.len(), 1);
    assert!(
        play.sample(&mut d, &library, 2, frame(steam), 2)
            .unwrap()
            .open_editor
    );
    play.pause(&mut d).unwrap();
    assert_eq!(d.keys.last(), Some(&DesktopState::default()));
    assert_eq!(d.buttons, [0; 4]);
    assert_eq!(d.pauses, 1);
    assert!(d.unplugged.is_empty());
    assert!(
        play.sample(&mut d, &library, 2, frame(steam), 3)
            .unwrap()
            .is_none()
    );
    assert_eq!(d.counters, [1; 4]);
    frames[2] = Some(frame(steam));
    play.select(&mut d, &library, [0; 4], &frames, [true; 4])
        .unwrap();
    assert!(
        play.sample(&mut d, &library, 2, frame(steam), 4)
            .unwrap()
            .is_none()
    );
    play.sample(&mut d, &library, 2, frame(0), 5).unwrap();
    assert!(
        play.sample(&mut d, &library, 2, frame(steam), 6)
            .unwrap()
            .open_editor
    );
    assert!(d.unplugged.is_empty());
}

#[test]
fn editor_request_keeps_live_input_until_the_window_receives_focus() {
    let (mut play, mut d, lib) = (Play::default(), Mock::default(), mock_lib());
    let frames = [Some(frame(0)); 4];
    play.select(&mut d, &lib, [0; 4], &frames, [true; 4])
        .unwrap();
    play.editor_attached = true;
    let steam = 1 << 10;
    play.sample(&mut d, &lib, 3, frame(2), 1).unwrap();
    for i in 2..10 {
        let buttons = if i % 2 == 0 { 3 } else { 0 };
        let event = play
            .sample(&mut d, &lib, 0, frame(steam | buttons), i)
            .unwrap();
        assert_eq!(event.open_editor, i == 2);
        assert_eq!(d.buttons, [if buttons != 0 { 4 } else { 0 }, 0, 0, 4]);
        assert_eq!(d.keys.last().unwrap().mouse != 0, buttons != 0);
        assert_eq!(d.pauses, 0);
    }
    play.sample(&mut d, &lib, 0, frame(0), 10).unwrap();
    assert!(
        play.sample(&mut d, &lib, 0, frame(steam), 11)
            .unwrap()
            .open_editor
    );
    play.disconnect(&mut d, 0).unwrap();
    play.sample(&mut d, &lib, 0, frame(0), 12).unwrap();
    assert!(
        play.sample(&mut d, &lib, 0, frame(steam), 13)
            .unwrap()
            .open_editor
    );
    play.pause(&mut d).unwrap();
    assert_eq!(d.buttons, [0; 4]);
    assert_eq!(d.pauses, 1);
}

#[test]
fn shared_keys_survive_one_players_release_and_another_players_disconnect() {
    let (mut play, mut d, library) = (Play::default(), Mock::default(), mock_lib());
    let frames = [Some(frame(0)); 4];
    play.select(&mut d, &library, [0; 4], &frames, [true; 4])
        .unwrap();
    for i in [3, 1, 2, 0] {
        play.sample(&mut d, &library, i, frame(1), 0).unwrap();
    }
    for i in 0..2 {
        play.sample(&mut d, &library, i, frame(0), 1).unwrap();
    }
    play.disconnect(&mut d, 2).unwrap();
    assert_eq!(d.keys.len(), 1);
    assert_eq!(d.keys[0].keys[3], 1 << 30);
    assert_eq!(d.keys[0].mouse, 1);
    play.disconnect(&mut d, 3).unwrap();
    assert_eq!(d.keys[1], DesktopState::default());
    assert_eq!(d.unplugged, vec![2, 3]);
}

#[test]
fn mapped_keys_and_mouse_cannot_latch_a_siblings_gyro() {
    use crate::axis::Activation;
    let mut merge = DesktopMerge::default();
    let mut devices = Mock::default();
    let mouse = index("mouse-right").unwrap();
    let key = index("key-65").unwrap();
    let pair = Outputs::pair(mouse, key);
    let none = DesktopButtons::default();
    let raw = "mouse-right+key-65"
        .parse::<Activation>()
        .unwrap()
        .desktop();
    let other = "key-66".parse::<Activation>().unwrap().desktop();
    let mut layout = crate::layout::Layout::default();
    let gyro = Axis {
        target: Target::RightStick,
        activation: "toggle:mouse-right|key-65".parse().unwrap(),
        ..Axis::stock(6)
    };
    layout.set_axis(0, 6, gyro).unwrap();
    layout.set_binding(
        0,
        0,
        Binding {
            output: mouse,
            also: key,
            ..Binding::default()
        },
    );
    let mut owner = Mapper::from_layout(&layout);
    let mut second = Mapper::from_layout(&layout);
    let local = owner.update(&frame(1), 0, 1);
    assert!(local.gyro_enabled);
    merge
        .send(&mut devices, 0, local.actions, [0; 2], false)
        .unwrap();
    assert_eq!(merge.physical(1, raw.union(other), true), other);
    second.set_gyro_buttons(merge.physical(1, raw, true));
    assert!(!second.update(&frame(0), 0, 1).gyro_enabled);
    // A second origin holding the same key keeps the exclusion alive.
    merge.send(&mut devices, 2, pair, [0; 2], false).unwrap();
    merge
        .send(&mut devices, 0, Outputs::default(), [0; 2], false)
        .unwrap();
    assert_eq!(merge.physical(1, raw, true), none);
    merge
        .send(&mut devices, 2, Outputs::default(), [0; 2], false)
        .unwrap();
    // Ignore cached reads older than the key-up, including a quick tap
    // between player 4's samples. Each reader must see its own release.
    assert_eq!(merge.physical(1, none, false), none);
    assert_eq!(merge.physical(1, raw, true), none);
    assert_eq!(merge.physical(1, none, true), none);
    assert_eq!(merge.physical(3, raw, true), none);
    second.set_gyro_buttons(merge.physical(1, raw, true));
    assert!(second.update(&frame(0), 0, 2).gyro_enabled);
    assert_eq!(merge.physical(3, none, true), none);
    assert_eq!(merge.physical(3, raw, true), raw);
}

#[test]
fn independent_wheel_edges_and_no_event_replay() {
    let (mut merge, mut d) = (DesktopMerge::default(), Mock::default());
    let up = Outputs::pair(index("wheel-up").unwrap(), 0);
    merge.send(&mut d, 0, up, [0; 2], false).unwrap();
    merge.send(&mut d, 0, up, [0; 2], false).unwrap();
    merge.send(&mut d, 1, up, [0; 2], false).unwrap();
    assert_eq!(
        d.keys.iter().map(|k| k.mouse).collect::<Vec<_>>(),
        vec![32, 0, 32, 0]
    );
}

#[test]
fn automatic_game_change_only_resets_the_changing_player() {
    let (mut p, mut d, mut lib) = (Play::default(), Mock::default(), Library::default());
    lib.add("New game", std::env::temp_dir().join("test"), None)
        .unwrap();
    for source in [0usize, 24, 30, 40] {
        lib.games[0].profile.layout.set_binding(
            0,
            source,
            Binding {
                output: index("key-32").unwrap(),
                mode: Mode::Toggle,
                ..Default::default()
            },
        );
    }
    lib.default.layout.set_binding(
        0,
        0,
        Binding {
            output: 3,
            mode: Mode::Toggle,
            ..Default::default()
        },
    );
    let mut frames = [Some(frame(0)); 4];
    p.select(&mut d, &lib, [0; 4], &frames, [true; 4]).unwrap();
    p.sample(&mut d, &lib, 1, frame(1), 0).unwrap();
    p.sample(&mut d, &lib, 1, frame(0), 10).unwrap();
    let mut held = frame(1);
    held.axes = [0, -31000, 0, 0, 32000, 0];
    held.pads[0] = Some((0.5, 0.5));
    frames[0] = Some(held);
    p.select(&mut d, &lib, [1, 0, 0, 0], &frames, [false; 4])
        .unwrap();
    held.axes[4] = 15000;
    p.sample(&mut d, &lib, 0, held, 20).unwrap();
    p.sample(&mut d, &lib, 0, frame(0), 30).unwrap();
    p.sample(&mut d, &lib, 1, frame(0), 35).unwrap();
    assert!(d.keys.is_empty());
    assert_eq!(d.buttons[1], 1 << 3);
    p.sample(&mut d, &lib, 0, frame(1), 40).unwrap();
    assert_eq!(d.keys[0].keys[0], 1 << 32);
}

#[test]
fn short_cue_mixes_with_game_and_expires() {
    let mut m = Haptic {
        cue: (100, 80),
        game: (0, 500),
        until: 500,
        ..Default::default()
    };
    assert_eq!(m.update(100), Some((100, 500)));
    assert_eq!(m.update(200), None);
    assert_eq!(m.update(250), Some((100, 500)));
    assert_eq!(m.update(500), Some((0, 500)));
    m.game = (0, 0);
    assert_eq!(m.update(501), Some((0, 0)));
    assert_eq!(m.update(900), None);
}

#[test]
fn resting_sticks_stay_neutral_in_play_without_clipping_small_aim_movements() {
    use crate::axis::{Axis, Target};
    let (mut play, mut d, mut lib) = (Play::default(), Mock::default(), Library::default());
    let mut f = Frame {
        stick_sensors: 3,
        axes: [984, -655, 655, -655, 0, 0],
        ..Default::default()
    };
    play.select(&mut d, &lib, [0; 4], &[Some(f); 4], [true; 4])
        .unwrap();
    play.sample(&mut d, &lib, 0, f, 0).unwrap();
    assert_eq!(d.axes[0], [0; 6]);
    f.buttons = 1 << 27;
    play.sample(&mut d, &lib, 0, f, 5).unwrap();
    assert_eq!(d.axes[0], [0, 0, 655, -655, 0, 0]);
    f.buttons = 0;
    play.sample(&mut d, &lib, 0, f, 10).unwrap();
    assert_eq!(d.axes[0], [0; 6]);
    // A pad without touch sensing must retain its configured zero deadzone.
    play.sample(
        &mut d,
        &lib,
        1,
        Frame {
            stick_sensors: 0,
            ..f
        },
        15,
    )
    .unwrap();
    assert_eq!(d.axes[1], f.axes);

    lib.default
        .layout
        .set_axis(
            0,
            1,
            Axis {
                target: Target::Mouse,
                ..Axis::stock(1)
            },
        )
        .unwrap();
    play.pause(&mut d).unwrap();
    play.select(&mut d, &lib, [0; 4], &[Some(f); 4], [true; 4])
        .unwrap();
    for i in 0..100 {
        play.sample(&mut d, &lib, 0, f, i * 5).unwrap();
    }
    assert_eq!(d.movement, [0; 2]);
    f.buttons = 1 << 27;
    for i in 100..200 {
        play.sample(&mut d, &lib, 0, f, i * 5).unwrap();
    }
    assert!(d.movement[0] > 0 && d.movement[1] < 0);
}

#[test]
fn slot_calibration_precedes_trigger_stages_and_never_affects_other_players() {
    use crate::calibration::{StickCenter, TriggerRange};
    let mut lib = Library::default();
    lib.calibration[2].triggers[0] = TriggerRange { min: 10, max: 70 };
    lib.calibration[2].sticks[0] = StickCenter { x: 0.1, y: 0.0 };
    lib.default.layout.set_digital(
        0,
        22,
        Binding {
            output: 2,
            ..Default::default()
        },
    );
    let mut d = Mock::default();
    let mut play = Play::default();
    play.select(&mut d, &lib, [0; 4], &[Some(frame(0)); 4], [true; 4])
        .unwrap();
    let mut raw = frame(0);
    raw.axes[0] = 3277;
    raw.axes[4] = 19660; // 60%, above full pull only for the calibrated pad.
    for slot in 0..4 {
        play.sample(&mut d, &lib, slot, raw, 20).unwrap();
    }
    assert!(d.axes[2][0].abs() <= 1);
    assert!(d.axes[2][4] > raw.axes[4]);
    assert_eq!(d.buttons, [0, 0, 1 << 2, 0]);
    assert_eq!(d.axes[0], raw.axes);
    assert_eq!(d.axes[1], raw.axes);
    assert_eq!(d.axes[3], raw.axes);
    play.disconnect(&mut d, 2).unwrap();
    play.sample(&mut d, &lib, 2, raw, 31).unwrap();
    assert_eq!(
        d.buttons[2], 0,
        "a squeeze across reconnect must start neutral"
    );
    play.sample(&mut d, &lib, 2, frame(0), 33).unwrap();
    play.sample(&mut d, &lib, 2, raw, 34).unwrap();
    assert_eq!(d.buttons[2], 1 << 2);
}

#[test]
fn vibration_setting_scales_only_game_motors_and_cues_end_cleanly() {
    let mut m = Haptic {
        game: (12000, 3000),
        cue: (2000, 9000),
        until: 100,
        reduction: 50,
        ..Default::default()
    };
    assert_eq!(m.update(1), Some((6000, 9000)));
    assert_eq!(m.update(90), None);
    assert_eq!(m.update(100), Some((6000, 1500)));
    m.reduction = 100;
    assert_eq!(m.update(101), Some((0, 0)));
    m.until = 150;
    assert_eq!(m.update(102), Some((2000, 9000)));
    assert_eq!(m.update(150), Some((0, 0)));
}

#[test]
fn resume_passes_stick_motion_and_restores_only_momentary_shortcuts() {
    let mut lib = Library::default();
    let l = &mut lib.default.layout;
    l.add_layer("Glide", 18, false, 0).unwrap();
    l.add_layer("Toggle", 5, true, 0).unwrap();
    l.add_layer("Delayed", 8, false, 250).unwrap();
    l.set_digital(
        0,
        8,
        Binding {
            output: EDITOR,
            ..Default::default()
        },
    );
    l.set_digital(
        1,
        0,
        Binding {
            output: 3,
            ..Default::default()
        },
    );
    let (mut p, mut d) = (Play::default(), Mock::default());
    let mut held = frame((1 << 18) | (1 << 5) | (1 << 8));
    held.axes = [20000, -3000, -7171, 8000, 0, 0];
    p.select(&mut d, &lib, [0; 4], &[Some(held); 4], [true; 4])
        .unwrap();
    p.sample(&mut d, &lib, 0, held, 1000).unwrap();
    assert_eq!(d.axes[0], held.axes);
    assert_eq!(p.players[0].layer, 1);
    held.buttons = (1 << 18) | 1;
    assert!(p.sample(&mut d, &lib, 0, held, 1010).unwrap().is_none());
    assert_eq!(d.buttons[0], 1 << 3);
    held.buttons = 0;
    p.sample(&mut d, &lib, 0, held, 1030).unwrap();
    assert_eq!(p.players[0].layer, 0);
    assert_eq!(d.buttons[0], 0);
    // A new press still works for the latch and for a short-tap action.
    p.sample(&mut d, &lib, 0, frame(1 << 5), 1050).unwrap();
    assert_eq!(p.players[0].layer, 2);
    p.sample(&mut d, &lib, 0, frame(1 << 8), 1070).unwrap();
    assert!(
        p.sample(&mut d, &lib, 0, frame(0), 1080)
            .unwrap()
            .open_editor
    );
    p.sample(&mut d, &lib, 1, frame(1 << 8), 1500).unwrap();
    p.sample(&mut d, &lib, 1, frame(1 << 8), 1749).unwrap();
    assert_eq!(p.players[1].layer, 0);
    p.sample(&mut d, &lib, 1, frame(1 << 8), 1750).unwrap();
    assert_eq!(p.players[1].layer, 3);
    assert!(d.keys.is_empty());
}

#[test]
fn resuming_a_held_set_switch_does_not_toggle_gyro_until_a_new_press() {
    let mut layout = crate::layout::Layout::default();
    let mut gyro = layout.axis(0, 6);
    gyro.target = crate::axis::Target::RightStick;
    gyro.activation = "toggle:l4".parse().unwrap();
    layout.set_axis(0, 6, gyro).unwrap();
    layout.add_layer("Aim", 16, false, 0).unwrap();
    let mut mapper = Mapper::from_layout(&layout);
    let l4 = 1 << 16;
    let mut gate = Gate::at(&frame(l4));
    for (ms, buttons, layer, enabled) in [
        (0, l4, 1, false),
        (4, l4, 1, false),
        (8, 0, 0, false),
        (12, l4, 1, true),
        (16, 0, 0, true),
    ] {
        let (f, modifiers) = gate.filter(&mut mapper, frame(buttons), ms);
        let sample = mapper.update(&f, modifiers, ms);
        assert_eq!((sample.layer, sample.gyro_enabled), (layer, enabled));
    }
}

#[test]
fn resuming_with_a_deflected_stick_keeps_motion_without_toggling_gyro() {
    for (key, axis, value) in [
        ("ls-up", 1, -25000),
        ("ls-right", 0, 22000),
        ("rs-down", 3, 30000),
        ("rs-left", 2, -30000),
    ] {
        let mut layout = crate::layout::Layout::default();
        let mut gyro = layout.axis(0, 6);
        gyro.target = Target::Mouse;
        gyro.activation = format!("toggle:{key}").parse().unwrap();
        layout.set_axis(0, 6, gyro).unwrap();
        let mut held = frame(0);
        held.axes[axis] = value;
        for initial in [held, frame(0)] {
            let mut mapper = Mapper::from_layout(&layout);
            let mut gate = Gate::at(&initial);
            // A new flick in the first live report is still a real press.
            let fresh = initial.axes[axis] == 0;
            for (ms, f, enabled) in [
                (0, held, fresh),
                (4, held, fresh),
                (8, frame(0), fresh),
                (12, held, !fresh),
            ] {
                let (filtered, modifiers) = gate.filter(&mut mapper, f, ms);
                let sample = mapper.update(&filtered, modifiers, ms);
                assert_eq!(sample.axes[axis], f.axes[axis]);
                assert_eq!(sample.gyro_enabled, enabled, "{key} at {ms} ms");
            }
        }
    }
}

#[test]
fn initial_desktop_sample_is_a_hold_and_not_a_new_toggle_press() {
    for key in [
        "key-65",
        "mouse-right",
        "key-65+mouse-right",
        "key-65|mouse-right",
    ] {
        for behavior in ["toggle", "hold", "pause"] {
            for delay in [0, 3] {
                let mut layout = crate::layout::Layout::default();
                let mut gyro = layout.axis(0, 6);
                gyro.target = Target::RightStick;
                gyro.activation = format!("{behavior}:{key}").parse().unwrap();
                layout.set_axis(0, 6, gyro).unwrap();
                let mut mapper = Mapper::from_layout(&layout);
                let mut gate = Gate::at(&frame(0));
                // X11 may not have a real sample until several frames into Play.
                for i in 0..delay + 5 {
                    let ms = 4 * i;
                    let (f, modifiers) = gate.filter(&mut mapper, frame(0), ms);
                    let down = i >= delay && i != delay + 2;
                    if i >= delay {
                        mapper.set_gyro_buttons(if down {
                            gyro.activation.desktop()
                        } else {
                            DesktopButtons::default()
                        });
                    }
                    let expected = match behavior {
                        "hold" => down,
                        "pause" => !down,
                        _ => i >= delay + 3,
                    };
                    assert_eq!(
                        mapper.update(&f, modifiers, ms).gyro_enabled,
                        expected,
                        "{behavior}:{key} delay {delay} report {i}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_new_controller_edge_can_complete_a_held_desktop_shortcut_on_resume() {
    for delay in [0, 3] {
        for already_held in [true, false] {
            let mut layout = crate::layout::Layout::default();
            let mut gyro = layout.axis(0, 6);
            gyro.target = Target::RightStick;
            gyro.activation = "toggle:ls-up+mouse-right".parse().unwrap();
            layout.set_axis(0, 6, gyro).unwrap();
            let mut mapper = Mapper::from_layout(&layout);
            let mut held = frame(0);
            held.axes[1] = -24000;
            let initial = if already_held { held } else { frame(0) };
            let mut gate = Gate::at(&initial);
            for i in 0..delay + 3 {
                let ms = 4 * i;
                let f = if i < delay { initial } else { held };
                let (f, modifiers) = gate.filter(&mut mapper, f, ms);
                if i >= delay {
                    mapper.set_gyro_buttons(gyro.activation.desktop());
                }
                assert_eq!(
                    mapper.update(&f, modifiers, ms).gyro_enabled,
                    i >= delay && !already_held
                );
            }
        }
    }
}

#[cfg(all(target_os = "linux", feature = "editor"))]
#[test]
#[ignore = "rust/qa/gyro.py holds A and the right mouse button on a private Xvfb display"]
fn x11_resume_with_physical_keys_held() {
    use std::time::{Duration, Instant};
    let display = std::env::var("PADRELAY_QA_GYRO_DISPLAY").expect("run rust/qa/gyro.py");
    assert_eq!(std::env::var("DISPLAY").unwrap(), display);
    for (shortcut, active, after_a) in [
        ("toggle:key-65+mouse-right", false, false),
        ("toggle:key-65+mouse-right+a", false, true),
        ("hold:key-65+mouse-right", true, true),
        ("pause:key-65+mouse-right", false, false),
    ] {
        let (mut play, mut d, mut lib) = (Play::default(), Mock::default(), Library::default());
        let mut gyro = Axis::stock(6);
        gyro.target = Target::RightStick;
        gyro.activation = shortcut.parse().unwrap();
        lib.default.layout.set_axis(0, 6, gyro).unwrap();
        let mut f = frame(0);
        f.gyro[1] = -3.0;
        play.select(&mut d, &lib, [0; 4], &[Some(f); 4], [true; 4])
            .unwrap();
        let start = Instant::now();
        let mut ms = 0;
        loop {
            play.sample(&mut d, &lib, 0, f, ms).unwrap();
            if play.players[0].gyro_keys.sampled_after(Some(start)) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "Missing X11 sample"
            );
            std::thread::sleep(Duration::from_millis(1));
            ms += 1;
        }
        assert_eq!(d.axes[0][2] != 0, active, "{shortcut} on resume");
        f.buttons = 1;
        play.sample(&mut d, &lib, 0, f, ms + 4).unwrap();
        assert_eq!(d.axes[0][2] != 0, after_a, "{shortcut} after A");
    }
}

#[test]
fn resuming_trigger_and_touch_shortcuts_keeps_old_gestures_out_of_desktop_actions() {
    use crate::axis::{Axis, Target};
    use crate::layout::Shortcut;
    let mut lib = Library::default();
    let l = &mut lib.default.layout;
    l.configure_set(
        None,
        "Navigation",
        Shortcut {
            source: 22,
            second: Some(30),
            ..Default::default()
        },
    )
    .unwrap();
    l.set_binding(
        1,
        43,
        Binding {
            output: index("key-32").unwrap(),
            ..Default::default()
        },
    );
    l.set_axis(
        1,
        5,
        Axis {
            target: Target::Mouse,
            ..Axis::stock(5)
        },
    )
    .unwrap();
    l.set_digital(
        0,
        24,
        Binding {
            output: EDITOR,
            ..Default::default()
        },
    );
    let mut f = frame(1 << 30);
    f.pads = [Some((0.7, 0.5)), Some((0.1, 0.1))];
    f.axes = [30000, 0, 0, 0, 31000, 0];
    let (mut p, mut d) = (Play::default(), Mock::default());
    p.select(&mut d, &lib, [0; 4], &[Some(f); 4], [true; 4])
        .unwrap();
    p.sample(&mut d, &lib, 0, f, 30).unwrap();
    assert_eq!(p.players[0].layer, 1);
    assert_eq!(d.axes[0], [0; 6]);
    f.pads[1] = Some((0.9, 0.8));
    p.sample(&mut d, &lib, 0, f, 32).unwrap();
    assert!(d.keys.is_empty());
    f.axes[0] = 0;
    p.sample(&mut d, &lib, 0, f, 35).unwrap();
    f.axes[0] = 30000;
    p.sample(&mut d, &lib, 0, f, 37).unwrap();
    assert_eq!(d.keys[0].keys[0], 1 << 32);
    f.axes[4] = 12000;
    assert_eq!(p.sample(&mut d, &lib, 0, f, 46).unwrap().set, Some(0));
    assert_eq!(d.axes[0][4], 0);
    assert_eq!(d.keys.last(), Some(&DesktopState::default()));
    assert!(p.sample(&mut d, &lib, 0, frame(0), 58).unwrap().is_none());
}

#[test]
fn hot_reload_resets_only_the_players_affected_by_a_saved_edit() {
    let play = Play::default();
    let mut old = Library::default();
    let temp = tempfile::tempdir().unwrap();
    old.add("Game", temp.path().join("Game.exe"), None).unwrap();
    let choices = [1, 0, 0, 1];
    assert_eq!(play.changed_slots(&old, &old, choices), [true; 4]);
    let mut play = Play {
        running: true,
        ..play
    };
    for (player, index) in play.players.iter_mut().zip(choices) {
        player.profile = index;
    }
    let mut next = old.clone();
    next.battery_alert = 20;
    assert_eq!(play.changed_slots(&old, &next, choices), [false; 4]);
    next.default.layout.set_reduction(76).unwrap();
    assert_eq!(
        play.changed_slots(&old, &next, choices),
        [false, true, true, false]
    );
    assert_eq!(
        play.changed_slots(&old, &next, [0, 0, 0, 1]),
        [true, true, true, false]
    );
}

#[test]
fn app_buttons_send_independent_fresh_presses_only() {
    let mut lib = Library::default();
    for id in [0, 10] {
        lib.default.layout.assign_app(
            0,
            id,
            crate::layout::AppTarget {
                source: format!("Library{id}.exe").into(),
                fingerprint: [id as u8; 32],
            },
        );
    }
    lib.default.layout.add_layer("Shift", 15, false, 0).unwrap();
    let (mut play, mut d) = (Play::default(), Mock::default());
    let steam = 1 << 10;
    play.select(&mut d, &lib, [0; 4], &[Some(frame(steam)); 4], [true; 4])
        .unwrap();
    for (i, (buttons, expected)) in [
        (steam, 0),
        (0, 0),
        (steam, steam),
        (steam, 0),
        (steam | 1, 1),
        (steam | (1 << 15), 0),
        (steam, 0),
        (0, 0),
        (steam | 1, steam | 1),
    ]
    .into_iter()
    .enumerate()
    {
        let ev = play
            .sample(&mut d, &lib, 0, frame(buttons), i as u64)
            .unwrap();
        assert_eq!(ev.app_presses, expected, "sample {i}");
    }
}

#[test]
fn overlay_presets_emit_hotkeys_instead_of_xbox_guide() {
    for ((output, also), modifier, key) in [
        (crate::actions::STEAM_OVERLAY, 160, 9),
        (crate::actions::GAME_BAR, 91, b'G'),
    ] {
        let mut lib = Library::default();
        lib.default.layout.set_binding(
            0,
            10,
            Binding {
                output,
                also,
                ..Default::default()
            },
        );
        let (mut play, mut d) = (Play::default(), Mock::default());
        play.select(&mut d, &lib, [0; 4], &[Some(frame(0)); 4], [true; 4])
            .unwrap();
        play.sample(&mut d, &lib, 0, frame(1 << 10), 1).unwrap();
        assert_eq!(
            d.keys.last(),
            Some(&DesktopState::default().with_vk(modifier).with_vk(key))
        );
        play.sample(&mut d, &lib, 0, frame(0), 2).unwrap();
        assert_eq!(d.keys.last(), Some(&DesktopState::default()));
    }
}

#[test]
fn osk_and_big_picture_fire_once_on_rising_edge_and_preserve_held_keys() {
    let mut lib = Library::default();
    lib.default.layout.set_binding(
        0,
        19,
        Binding {
            output: TOGGLE_OSK,
            ..Default::default()
        },
    );
    lib.default.layout.set_binding(
        0,
        10,
        Binding {
            output: OPEN_BIG_PICTURE,
            ..Default::default()
        },
    );
    lib.default.layout.set_binding(
        0,
        0,
        Binding {
            output: index("key-65").unwrap(),
            ..Default::default()
        },
    );
    let (mut play, mut d) = (Play::default(), Mock::default());
    play.select(&mut d, &lib, [0; 4], &[Some(frame(0)); 4], [true; 4])
        .unwrap();

    // Player 2 holds A -> key 'A' down.
    play.sample(&mut d, &lib, 1, frame(1), 1).unwrap();
    let held_a = DesktopState::default().with_vk(b'A');
    assert_eq!(d.keys.last(), Some(&held_a));
    let before = d.keys.len();

    // Player 1 presses Quick -> TOGGLE_OSK rising edge emits Win+Ctrl+O pulse on Windows only.
    let quick = 1 << 19;
    let steam = 1 << 10;
    assert!(
        play.sample(&mut d, &lib, 0, frame(quick), 2)
            .unwrap()
            .is_none()
    );
    #[cfg(windows)]
    {
        let mut chord = held_a;
        for vk in crate::desktop::OSK_CHORD_KEYS {
            chord = chord.with_vk(vk);
        }
        assert_eq!(&d.keys[before..], &[chord, held_a]);
    }
    #[cfg(not(windows))]
    assert_eq!(d.keys.len(), before);

    // Holding Quick does not repeat the OSK pulse.
    let after_edge = d.keys.len();
    play.sample(&mut d, &lib, 0, frame(quick), 3).unwrap();
    assert_eq!(d.keys.len(), after_edge);

    // Player 1 presses Steam -> OPEN_BIG_PICTURE fires once on rising edge.
    let first = play.sample(&mut d, &lib, 0, frame(steam), 4).unwrap();
    assert!(first.open_big_picture && !first.open_editor && first.set.is_none());
    assert!(
        play.sample(&mut d, &lib, 0, frame(steam), 5)
            .unwrap()
            .is_none()
    );
    play.disconnect(&mut d, 0).unwrap();
    play.sample(&mut d, &lib, 0, frame(0), 6).unwrap();
    assert!(
        play.sample(&mut d, &lib, 0, frame(steam), 7)
            .unwrap()
            .open_big_picture
    );
    assert_eq!(d.keys.last(), Some(&held_a));
}

#[test]
fn xbox_recovery_is_per_player_and_survives_hotplug_and_game_changes() {
    let mut lib = mock_lib();
    lib.default.layout.set_binding(
        0,
        19,
        Binding {
            output: TOGGLE_OSK,
            ..Default::default()
        },
    );
    let dir = tempfile::tempdir().unwrap();
    lib.add("Game", dir.path().join("Game.exe"), Some(0))
        .unwrap();
    let original = lib.clone();
    let mut play = Play {
        xbox_only: [true, false, false, false],
        ..Default::default()
    };
    let mut d = Mock::default();
    let neutral = [Some(frame(0)); 4];
    play.select(&mut d, &lib, [0; 4], &neutral, [true; 4])
        .unwrap();
    for step in 0..4 {
        match step {
            1 => {
                play.disconnect(&mut d, 0).unwrap();
                play.sample(&mut d, &lib, 0, frame(0), 10).unwrap();
            }
            2 => play
                .select(&mut d, &lib, [1, 0, 0, 0], &neutral, [false; 4])
                .unwrap(),
            #[cfg(windows)]
            3 => play.reset_players_after_lock(&lib, &neutral),
            _ => (),
        }
        let now = 10 * step + 1;
        let presses = d.keys.len();
        play.sample(&mut d, &lib, 0, frame(1 | (1 << 19)), now)
            .unwrap();
        assert_eq!(d.buttons[0], 1 << index("a").unwrap());
        assert_eq!(d.keys.len(), presses);
        play.sample(&mut d, &lib, 0, frame(0), now + 1).unwrap();
        assert_eq!(d.buttons[0], 0);
    }
    play.sample(&mut d, &lib, 1, frame(1), 40).unwrap();
    assert_eq!(d.keys.last().unwrap().mouse, 1);
    play.pause(&mut d).unwrap();
    play.select(&mut d, &lib, [0; 4], &neutral, [true; 4])
        .unwrap();
    play.sample(&mut d, &lib, 0, frame(1), 50).unwrap();
    assert_eq!(d.keys.last().unwrap().mouse, 1);
    assert_eq!(lib, original);
}

#[cfg(windows)]
#[test]
fn locked_profile_switch_cannot_create_a_gamepad() {
    let mut devices = Native {
        private_endpoints: true,
        game_suspended: true,
        ..Default::default()
    };
    devices.send(0, 0, [0; 6]).unwrap();
    assert!(devices.pads.iter().all(Option::is_none));
}

#[cfg(all(windows, not(feature = "legacy-bridge")))]
#[test]
fn xbox_recovery_keeps_a_single_failed_attach_in_play() {
    let mut devices = Native {
        private_endpoints: true,
        ..Default::default()
    };
    let ids = [Some(7), None, None, None];
    devices.faults[0].fail(0, "temporary attach error".into(), 2000);
    assert!(devices.faults[0].take_warning().is_some());
    devices.check(&ids, true).unwrap();
    let report = devices.report(100, ids, true);
    assert_eq!(InputStatus::for_pad(&report, 0), InputStatus::Unavailable);
    assert!(devices.faults[0].waiting(100));
    assert!(!devices.faults[0].waiting(2000));
}

/// Where the pointer is, and whether PadRelay is in front and below it.
struct Around(Option<(i32, i32)>, bool, bool);
/// Steam answers the D-pad, or the pointer rests against the right edge.
struct Special(bool);
impl pointer::Screen for Special {
    fn pointer(&self) -> Option<(i32, i32)> {
        Some((99, 9))
    }
    fn front(&self) -> bool {
        true
    }
    fn over(&self) -> bool {
        true
    }
    fn arrow(&self) -> bool {
        self.0
    }
    fn walled(&self, _: (i32, i32), by: (f32, f32)) -> bool {
        by.0 > 0.0
    }
}
impl pointer::Screen for Around {
    fn pointer(&self) -> Option<(i32, i32)> {
        self.0
    }
    fn front(&self) -> bool {
        self.1
    }
    fn over(&self) -> bool {
        self.2
    }
}
const HERE: Around = Around(None, true, true);
const REACH: Reach = Reach {
    process: 1,
    trigger: true,
    over: true,
};
const A: u64 = 1;
const B: u64 = 2;
const LEFT: u8 = 1;
fn seen(at: (i32, i32)) -> Around {
    Around(Some(at), true, true)
}
/// A finger on the right pad, with buttons.
fn at(x: f32, buttons: u64) -> Frame {
    Frame {
        pads: [None, Some((x, 0.5))],
        ..frame(buttons)
    }
}

#[test]
fn the_editor_pointer_clicks_only_while_aiming_and_yields_to_steam() {
    const PAD: u64 = 1 << 20;
    let mut trigger = at(0.5, 0);
    trigger.axes[5] = 32767;
    let (mut p, mut d) = (pointer::Pointer::default(), Mock::default());
    p.start(&mut d, REACH).unwrap();
    // Looking up A on the picture before aiming cannot click.
    p.sample(&mut d, 0, frame(A), 0, &seen((9, 9))).unwrap();
    // Steam moves the pointer during the whole swipe. Stay out of its way.
    for (x, ms) in [(0.1, 10), (0.2, 50), (0.4, 90), (0.8, 130)] {
        p.sample(&mut d, 0, at(x, A | B), ms, &seen((ms as i32, 9)))
            .unwrap();
    }
    assert!(d.keys.is_empty() && d.movement == [0; 2]);

    // The pointer rests during the next swipe, so PadRelay moves it.
    p.sample(&mut d, 0, frame(0), 200, &HERE).unwrap();
    for (x, ms) in [(0.1, 210), (0.2, 250), (0.3, 290), (0.5, 300)] {
        p.sample(&mut d, 0, at(x, A), ms, &seen((9, 9))).unwrap();
    }
    assert!(d.movement[0] > 0 && d.movement[1] == 0);
    // A was already down before the swipe. Each press counts once from now on.
    assert!(d.keys.iter().all(|k| *k == DesktopState::default()));
    let mut ms = 310;
    for f in [at(0.5, A), at(0.5, PAD), trigger] {
        for (f, mouse) in [(at(0.5, 0), 0), (f, LEFT), (f, LEFT), (at(0.5, 0), 0)] {
            p.sample(&mut d, 0, f, ms, &HERE).unwrap();
            assert_eq!(d.keys.last().unwrap().mouse, mouse);
            ms += 10;
        }
    }
    p.sample(&mut d, 0, at(0.5, B), ms, &HERE).unwrap();
    assert_eq!(d.keys.last(), Some(&DesktopState::default().with_vk(27)));
    p.sample(&mut d, 0, frame(A), ms + 4000, &HERE).unwrap();
    assert_eq!(d.keys.last().unwrap().mouse, LEFT);
    p.stop(&mut d).unwrap();
    assert_eq!(d.keys.last(), Some(&DesktopState::default()));

    // A press long after the last touch is a look-up again.
    p.start(&mut d, REACH).unwrap();
    for (x, ms) in [(0.1, 0), (0.3, 70)] {
        p.sample(&mut d, 0, at(x, 0), ms, &HERE).unwrap();
    }
    let before = d.keys.len();
    p.sample(&mut d, 0, frame(0), 5000, &HERE).unwrap();
    p.sample(&mut d, 0, frame(A), 5100, &HERE).unwrap();
    assert_eq!(d.keys.len(), before);
    assert!(d.counters == [0; 4] && d.unplugged.is_empty());
}

#[test]
fn the_editor_pointer_never_presses_into_another_app() {
    const BESIDE: Around = Around(None, true, false);
    const BEHIND: Around = Around(None, false, true);
    let escape = DesktopState::default().with_vk(27);
    let scroll = Frame {
        pads: [Some((0.5, 0.05)), None],
        ..frame(0)
    };
    let mut pull = at(0.5, 0);
    pull.axes[5] = 32767;
    let (mut p, mut d) = (pointer::Pointer::default(), Mock::default());
    let mut ms = 0;
    let mut play = |p: &mut pointer::Pointer, f: Frame, screen: &Around| {
        ms += 100;
        let (from, sent) = (d.movement, d.keys.len());
        p.sample(&mut d, 0, f, ms, screen).unwrap();
        let mut now = d.keys.last().copied().unwrap_or_default();
        // A wheel step is taken back as soon as it is sent.
        now.mouse |= d.keys[sent..].iter().fold(0, |m, k| m | (k.mouse & 96));
        (now, d.movement != from)
    };
    let still = |mouse| DesktopState {
        mouse,
        ..Default::default()
    };
    p.start(&mut Mock::default(), REACH).unwrap();
    for (f, screen, keys) in [
        (at(0.1, 0), HERE, still(0)),
        (at(0.5, 0), HERE, still(0)),
        // Beside the window nothing is pressed, not even after sliding back.
        (at(0.5, A), BESIDE, still(0)),
        (at(0.5, A), HERE, still(0)),
        (at(0.5, 0), HERE, still(0)),
        (scroll, BESIDE, still(0)),
        (scroll, HERE, still(32)),
        // A drag may leave the window. Letting go counts anywhere.
        (at(0.5, A), HERE, still(LEFT)),
        (at(0.5, A), BESIDE, still(LEFT)),
        (at(0.5, 0), BESIDE, still(0)),
        // Keys follow the focus, not the pointer.
        (at(0.5, B), BESIDE, escape),
        (at(0.5, A), HERE, still(LEFT)),
        // Another app came forward: let go of everything, and start over.
        (at(0.5, A), BEHIND, still(0)),
        (at(0.5, A | B), BEHIND, still(0)),
        (at(0.5, A | B), HERE, still(0)),
        (at(0.5, B), HERE, still(0)),
        (at(0.5, A | B), HERE, still(LEFT)),
    ] {
        assert_eq!(play(&mut p, f, &screen).0, keys, "{f:?} {}", screen.2);
    }
    assert!(!play(&mut p, at(0.9, 0), &BEHIND).1);
    assert!(!play(&mut p, at(0.5, 0), &HERE).1 && play(&mut p, at(0.9, 0), &BESIDE).1);

    // While its range is measured, R2 is not a click. A still finishes that.
    let measure = Reach {
        trigger: false,
        ..REACH
    };
    p.start(&mut Mock::default(), measure).unwrap();
    for (f, mouse) in [
        (at(0.1, 0), 0),
        (at(0.5, 0), 0),
        (pull, 0),
        (at(0.5, A), LEFT),
        (at(0.5, 0), 0),
    ] {
        assert_eq!(play(&mut p, f, &HERE).0, still(mouse));
    }
}

#[test]
fn the_dpad_moves_between_controls_and_a_picks_the_one_it_reached() {
    const DOWN: u64 = 1 << 12;
    const X: u64 = 1 << 2;
    let key = |vk| DesktopState::default().with_vk(vk);
    let (none, down, enter) = (DesktopState::default(), key(40), key(13));
    let click = DesktopState {
        mouse: LEFT,
        ..Default::default()
    };
    let (mut p, mut d) = (pointer::Pointer::default(), Mock::default());
    let mut play = |p: &mut pointer::Pointer, f, ms, screen: &dyn Fn() -> Around| {
        p.sample(&mut d, 0, f, ms, &screen()).unwrap();
        d.keys.last().copied().unwrap_or_default()
    };
    p.start(&mut Mock::default(), REACH).unwrap();
    let here = || HERE;
    // A alone is still a look-up. A quick first tap counts once it is clear
    // that nobody else answers it.
    for (f, ms, keys) in [
        (frame(A), 0, none),
        (frame(0), 10, none),
        (frame(DOWN), 20, none),
        (frame(0), 50, none),
        (frame(0), 90, down),
        (frame(0), 100, none),
        (frame(DOWN), 110, down),
        (frame(0), 120, none),
        // However long it takes to decide. X itself does nothing.
        (frame(X), 60_000, none),
        (frame(A), 60_010, enter),
        (frame(0), 60_020, none),
        (frame(B), 60_030, key(27)),
        (frame(0), 60_040, none),
        // A finger resting on the pad changes nothing, moving it does.
        (at(0.5, 0), 60_050, none),
        (at(0.5, DOWN), 60_060, down),
        (at(0.51, A), 60_070, enter),
        (at(0.51, 0), 60_080, none),
        // Nobody else moves the pointer, which takes a moment to see.
        (at(0.7, 0), 60_095, none),
        (at(0.7, A), 60_097, enter),
        (at(0.7, 0), 60_098, none),
        (at(0.8, 0), 60_120, none),
        (at(0.8, A), 60_130, click),
        // This press started as a click, so it ends as one.
        (
            at(0.8, A | DOWN),
            60_140,
            DesktopState {
                mouse: LEFT,
                ..down
            },
        ),
        (at(0.8, 0), 60_150, none),
        (at(0.8, A), 60_160, enter),
        (at(0.8, 0), 60_170, none),
    ] {
        assert_eq!(play(&mut p, f, ms, &here), keys, "{ms}");
    }
    // Keys follow the focus, so another app must not get them.
    let behind = || Around(None, false, true);
    assert_eq!(play(&mut p, frame(DOWN | A), 60_180, &behind), none);
    assert_eq!(play(&mut p, frame(DOWN | A), 60_190, &here), none);

    // Steam already sends the arrow keys for this pad.
    let (mut p, mut d) = (pointer::Pointer::default(), Mock::default());
    p.start(&mut d, REACH).unwrap();
    for (f, ms) in [(frame(DOWN), 0), (frame(DOWN), 100), (frame(A), 200)] {
        p.sample(&mut d, 0, f, ms, &Special(true)).unwrap();
    }
    assert!(d.keys.is_empty());
    // Steam moves the pointer but leaves the D-pad alone. Both of two quick
    // taps count, and A picks until Steam's pointer goes elsewhere.
    let (mut p, mut d) = (pointer::Pointer::default(), Mock::default());
    p.start(&mut d, REACH).unwrap();
    for (f, ms, keys) in [
        (frame(DOWN), 0, none),
        (frame(0), 20, none),
        (frame(1 << 14), 40, none),
        (frame(0), 70, down.with_vk(39)),
        (frame(0), 80, none),
        (at(0.1, 0), 100, none),
        (at(0.3, 0), 130, none),
        (at(0.5, 0), 170, none),
        (at(0.5, A), 180, none),
        (at(0.5, 0), 190, none),
        (at(0.5, DOWN), 200, down),
        (at(0.5, A), 210, enter),
    ] {
        p.sample(&mut d, 0, f, ms, &seen((ms as i32, 9))).unwrap();
        assert_eq!(d.keys.last().copied().unwrap_or_default(), keys, "{ms}");
    }
    assert_eq!(d.movement, [0; 2]);
    // Pushing against the edge of the screen proves nothing.
    p.start(&mut d, REACH).unwrap();
    for (x, ms) in [(0.1, 0), (0.5, 70), (0.9, 140)] {
        p.sample(&mut d, 0, at(x, 0), ms, &Special(false)).unwrap();
    }
    assert_eq!(p.woke(150), None);
    p.sample(&mut d, 0, at(0.02, 0), 160, &Special(false))
        .unwrap();
    assert_eq!(p.woke(170), Some([true, false, false, false]));
    // Moving the pointer says nothing about who answers the D-pad.
    for (f, ms, steam, keys) in [
        (frame(DOWN), 200, true, none),
        (frame(DOWN), 300, true, none),
        (frame(0), 310, false, none),
        // Without Steam, a quick first tap counts once.
        (frame(DOWN), 400, false, none),
        (frame(0), 430, false, none),
        (frame(0), 470, false, down),
        (frame(0), 480, false, none),
        (frame(DOWN), 490, false, down),
    ] {
        p.sample(&mut d, 0, f, ms, &Special(steam)).unwrap();
        assert_eq!(d.keys.last().copied().unwrap_or_default(), keys, "{ms}");
    }
}

#[test]
fn a_light_trigger_touch_cannot_click_after_leaving_the_window() {
    let pull = |raw| {
        let mut f = at(0.5, 0);
        f.axes[5] = raw;
        f
    };
    let (mut p, mut d) = (pointer::Pointer::default(), Mock::default());
    p.start(&mut d, REACH).unwrap();
    let outside = Around(None, true, false);
    for (f, ms, screen) in [
        (at(0.1, 0), 0, &HERE),
        (at(0.5, 0), 70, &HERE),
        (pull(3000), 80, &HERE),
        (pull(20_000), 90, &outside),
        (pull(32_767), 100, &outside),
        (pull(32_767), 110, &HERE),
    ] {
        p.sample(&mut d, 0, f, ms, screen).unwrap();
        assert_eq!(d.keys.last().copied().unwrap_or_default().mouse, 0, "{ms}");
    }
    // Pulling deeper during a drag stays one press.
    for (raw, ms, screen, mouse) in [
        (0, 120, &HERE, 0),
        (8000, 130, &HERE, LEFT),
        (32_767, 140, &outside, LEFT),
        (8000, 150, &outside, LEFT),
        (0, 160, &outside, 0),
    ] {
        p.sample(&mut d, 0, pull(raw), ms, screen).unwrap();
        assert_eq!(
            d.keys.last().copied().unwrap_or_default().mouse,
            mouse,
            "{ms}"
        );
    }
}

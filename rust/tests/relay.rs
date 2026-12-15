//! Isolated public-API tests for slot mappers. No devices and no private mappings.

use padrelay::analog::Tuning;
use padrelay::engine::{Binding, Mode};
use padrelay::input::Frame;
use padrelay::layout::{INPUTS, Layout};
use padrelay::runtime::{Mapper, Sample};

#[test]
fn one_through_four_mappers_stay_independent() {
    let layout = Layout::default();
    let tuning = Tuning::default();
    let names = ["a", "b", "x", "y"];

    for count in 1..=4 {
        let mut mappers: Vec<Mapper> = (0..count)
            .map(|_| Mapper::new(&layout, tuning.clone()))
            .collect();
        let frames: Vec<Frame> = (0..count)
            .map(|slot| frame(input_bit(names[slot]), [0; 6]))
            .collect();
        let mut seen = Vec::with_capacity(count);

        for slot in 0..count {
            let sample = mappers[slot].update(&frames[slot], 0, 0);
            assert_eq!(
                sample.buttons,
                output_bit(&layout, 0, names[slot]),
                "count {count} slot {slot}"
            );
            assert_eq!(sample.axes, [0; 6], "count {count} slot {slot}");
            assert_eq!(sample.layer, 0, "count {count} slot {slot}");
            assert_eq!(sample.pulses, 0, "count {count} slot {slot}");
            assert_eq!(sample.repeating, 0, "count {count} slot {slot}");
            seen.push(sample);
        }

        for slot in (0..count).rev() {
            let sample = mappers[slot].update(&frames[slot], 0, 30);
            assert_slot(&sample, &seen[slot], slot);
        }

        let released = mappers[count - 1].update(&blank(), 0, 45);
        assert_eq!(released.buttons, 0, "count {count}");
        assert_eq!(released.axes, [0; 6], "count {count}");
        assert_eq!(released.layer, 0, "count {count}");
        assert_eq!(released.repeating, 0, "count {count}");
        for slot in 0..count - 1 {
            let sample = mappers[slot].update(&frames[slot], 0, 45);
            assert_slot(&sample, &seen[slot], slot);
        }
    }
}

#[test]
fn hold_layer_rapid_remap_keeps_other_slots_held() {
    let tuning = Tuning::default();
    let (layout, layer) = shift_layout();
    let (shortcut, latch, hold_ms) = layout.shortcut(layer).expect("hold layer shortcut");
    assert!(!latch);
    assert!(hold_ms >= 1);
    assert_eq!(layout.binding(0, shortcut).output, 0);

    let action = idx("a");
    let extra = idx("x");
    let binding = layout.binding(layer, action);
    assert_eq!(binding.mode, Mode::Rapid);
    assert!(binding.rate >= 1);
    let rapid_bit = 1u64 << binding.output;
    let action_bit = output_bit(&layout, 0, "a");
    let extra_bit = output_bit(&layout, 0, "x");
    assert_ne!(rapid_bit, action_bit);
    assert_ne!(rapid_bit, extra_bit);
    assert_ne!(action_bit, extra_bit);

    let axes = partial_axes(percent(90), percent(40));
    let chord = (1u64 << shortcut) | (1u64 << action) | (1u64 << extra);
    let mut frames = [
        frame(chord, axes),
        frame(input_bit("y"), [0; 6]),
        frame(input_bit("lb"), [0; 6]),
        frame(input_bit("rb"), [0; 6]),
    ];
    let mut mappers: [Mapper; 4] = std::array::from_fn(|_| Mapper::new(&layout, tuning.clone()));

    let base = mappers[0].update(&frames[0], 0, 0);
    assert_eq!(base.layer, 0);
    assert_eq!(base.buttons, action_bit | extra_bit);
    assert_eq!(base.repeating, 0);
    assert_eq!(base.pulses, 0);
    assert_passthrough(base.axes, axes);

    let mut baselines = [Sample::default(); 3];
    let bystanders = ["y", "lb", "rb"];
    for (index, name) in bystanders.into_iter().enumerate() {
        let slot = index + 1;
        frames[slot] = frame(input_bit(name), [0; 6]);
        baselines[index] = mappers[slot].update(&frames[slot], 0, 0);
        assert_eq!(baselines[index].buttons, output_bit(&layout, 0, name));
        assert_eq!(baselines[index].layer, 0);
        assert_eq!(baselines[index].axes, [0; 6]);
        assert_eq!(baselines[index].pulses, 0);
        assert_eq!(baselines[index].repeating, 0);
    }

    let entered_at = u64::from(hold_ms);
    let before = mappers[0].update(&frames[0], 0, entered_at - 1);
    assert_eq!(before.layer, 0);
    assert_eq!(before.buttons, action_bit | extra_bit);
    assert_eq!(before.repeating, 0);
    assert_eq!(before.pulses, 0);
    assert_passthrough(before.axes, axes);
    assert_other_slots(&mut mappers, &frames, &baselines, entered_at - 1);

    let entered = mappers[0].update(&frames[0], 0, entered_at);
    assert_eq!(entered.layer, layer);
    assert_eq!(entered.buttons, rapid_bit | extra_bit);
    assert_eq!(entered.repeating, rapid_bit);
    assert!(entered.pulses >= 1);
    assert_passthrough(entered.axes, axes);
    assert_other_slots(&mut mappers, &frames, &baselines, entered_at);

    let window = (1_000 / u64::from(binding.rate)).max(1) * 3;
    let mut saw_off = false;
    let mut resumed = false;
    for t in (entered_at + 1)..=(entered_at + window) {
        assert_other_slots(&mut mappers, &frames, &baselines, t);
        let sample = mappers[0].update(&frames[0], 0, t);
        assert_eq!(sample.layer, layer);
        assert_eq!(sample.repeating, rapid_bit);
        assert_eq!(sample.buttons & extra_bit, extra_bit);
        assert_eq!(sample.buttons & action_bit, 0);
        assert_passthrough(sample.axes, axes);
        if sample.buttons & rapid_bit == 0 {
            assert_eq!(sample.buttons, extra_bit);
            saw_off = true;
        } else {
            assert_eq!(sample.buttons, rapid_bit | extra_bit);
            if saw_off {
                assert!(sample.pulses > entered.pulses);
                resumed = true;
                break;
            }
        }
    }
    assert!(saw_off, "rapid remap stayed on while the input was held");
    assert!(resumed, "rapid remap did not fire again");

    let end = entered_at + window + 20;
    let cleared = mappers[0].update(&blank(), 0, end);
    assert_eq!(cleared.layer, 0);
    assert_eq!(cleared.buttons, 0);
    assert_eq!(cleared.repeating, 0);
    assert_eq!(cleared.axes, [0; 6]);
    let later = mappers[0].update(&blank(), 0, end + 5_000);
    assert_eq!(later.layer, 0);
    assert_eq!(later.buttons, 0);
    assert_eq!(later.repeating, 0);
    assert_eq!(later.axes, [0; 6]);
    assert_eq!(later.pulses, cleared.pulses);
    assert_other_slots(&mut mappers, &frames, &baselines, end + 5_000);
}

#[test]
fn replacement_leaves_no_stuck_state() {
    let tuning = Tuning::default();
    let stock = Layout::default();
    let mut sticky = Layout::default();
    let b_bit = output_bit(&sticky, 0, "b");
    sticky.set_binding(
        0,
        idx("a"),
        Binding {
            output: sticky.binding(0, idx("b")).output,
            also: 0,
            mode: Mode::Toggle,
            rate: 0,
            delay_ms: 0,
        },
    );

    let mut slots = [
        Mapper::new(&sticky, tuning.clone()),
        Mapper::new(&stock, tuning.clone()),
        Mapper::new(&stock, tuning.clone()),
        Mapper::new(&stock, tuning.clone()),
    ];
    let frames = [
        blank(),
        frame(input_bit("y"), [0; 6]),
        frame(input_bit("lb"), [0; 6]),
        frame(input_bit("rb"), [0; 6]),
    ];
    let mut baselines = [Sample::default(); 3];
    for (index, name) in ["y", "lb", "rb"].into_iter().enumerate() {
        baselines[index] = slots[index + 1].update(&frames[index + 1], 0, 0);
        assert_eq!(baselines[index].buttons, output_bit(&stock, 0, name));
        assert_eq!(baselines[index].axes, [0; 6]);
        assert_eq!(baselines[index].layer, 0);
    }

    let pressed = slots[0].update(&frame(input_bit("a"), [0; 6]), 0, 0);
    assert_eq!(pressed.buttons, b_bit);
    let stuck = slots[0].update(&blank(), 0, 40);
    assert_eq!(stuck.buttons, b_bit);
    assert_eq!(stuck.layer, 0);

    slots[0] = Mapper::new(&sticky, tuning.clone());
    let clean = slots[0].update(&blank(), 0, 40);
    assert_eq!(clean.buttons, 0);
    assert_eq!(clean.repeating, 0);
    assert_eq!(clean.pulses, 0);
    assert_eq!(clean.layer, 0);
    assert_eq!(clean.axes, [0; 6]);
    let future = slots[0].update(&blank(), 0, 50_000);
    assert_eq!(future.buttons, 0);
    assert_eq!(future.repeating, 0);
    assert_eq!(future.pulses, 0);
    assert_eq!(future.axes, [0; 6]);
    assert_other_slots(&mut slots, &frames, &baselines, 50_000);

    let axes = partial_axes(percent(90), percent(40));
    let mut unbound = Layout::default();
    unbound.set_binding(0, idx("a"), Binding::default());
    slots[0] = Mapper::new(&unbound, tuning.clone());
    let replaced = slots[0].update(&frame(input_bit("a"), axes), 0, 80);
    assert_eq!(replaced.buttons, 0);
    assert_eq!(replaced.repeating, 0);
    assert_eq!(replaced.layer, 0);
    assert_passthrough(replaced.axes, axes);
    assert_other_slots(&mut slots, &frames, &baselines, 80);

    let (layout, layer) = shift_layout();
    let (shortcut, _, hold_ms) = layout.shortcut(layer).expect("hold layer shortcut");
    let action = idx("a");
    let extra = idx("x");
    let rapid_bit = 1u64 << layout.binding(layer, action).output;
    let action_bit = output_bit(&layout, 0, "a");
    let extra_bit = output_bit(&layout, 0, "x");
    let chord = frame(
        (1u64 << shortcut) | (1u64 << action) | (1u64 << extra),
        axes,
    );
    let mut previous = Mapper::new(&layout, tuning.clone());
    assert_eq!(previous.update(&chord, 0, 0).layer, 0);
    let active = previous.update(&chord, 0, u64::from(hold_ms));
    assert_eq!(active.layer, layer);
    assert_eq!(active.repeating, rapid_bit);
    assert_ne!(active.buttons & rapid_bit, 0);
    drop(previous);

    slots[0] = Mapper::new(&layout, tuning.clone());
    let restarted = slots[0].update(&chord, 0, u64::from(hold_ms));
    assert_eq!(restarted.layer, 0);
    assert_eq!(restarted.repeating, 0);
    assert_eq!(restarted.pulses, 0);
    assert_eq!(restarted.buttons, action_bit | extra_bit);
    assert_passthrough(restarted.axes, axes);

    let cleared = slots[0].update(&blank(), 0, u64::from(hold_ms));
    assert_eq!(cleared.buttons, 0);
    assert_eq!(cleared.repeating, 0);
    assert_eq!(cleared.layer, 0);
    assert_eq!(cleared.axes, [0; 6]);
    let later = slots[0].update(&blank(), 0, u64::from(hold_ms) + 10_000);
    assert_eq!(later.buttons, 0);
    assert_eq!(later.repeating, 0);
    assert_eq!(later.pulses, cleared.pulses);
    assert_eq!(later.axes, [0; 6]);
    assert_other_slots(&mut slots, &frames, &baselines, u64::from(hold_ms) + 10_000);
}

#[test]
fn stock_sticks_and_triggers_pass_partial_travel() {
    let tuning = Tuning::default();
    assert!(tuning.valid());
    assert_eq!(tuning.deadzone, 0);
    assert_eq!(tuning.sensitivity, 100);
    assert!(
        tuning.full < 90,
        "stock 90% travel must sit past the full-pull threshold"
    );
    assert!(!tuning.invert_y);

    let layout = Layout::default();
    let left = percent(90);
    let right = percent(40);
    assert!(left < i16::MAX && right < i16::MAX);

    let mut mapper = Mapper::new(&layout, tuning.clone());
    let partial = partial_axes(left, right);
    let sample = mapper.update(&frame(input_bit("a"), partial), 0, 0);
    assert_eq!(sample.buttons, output_bit(&layout, 0, "a"));
    assert_passthrough(sample.axes, partial);

    let swapped = partial_axes(right, left);
    let sample = mapper.update(&frame(0, swapped), 0, 30);
    assert_eq!(sample.buttons, 0);
    assert_passthrough(sample.axes, swapped);

    let sample = mapper.update(&blank(), 0, 40);
    assert_eq!(sample.buttons, 0);
    assert_eq!(sample.axes, [0; 6]);

    let rails = [i16::MAX, i16::MIN, i16::MIN, i16::MAX, left, left];
    let sample = mapper.update(&frame(0, rails), 0, 50);
    assert_eq!(sample.axes[0], i16::MAX);
    assert_eq!(sample.axes[1], i16::MIN);
    assert_eq!(sample.axes[2], i16::MIN);
    assert_eq!(sample.axes[3], i16::MAX);
    assert_eq!(sample.axes[4], left);
    assert_eq!(sample.axes[5], left);
    assert_ne!(sample.axes[4], i16::MAX);

    let plans = [
        (percent(90), percent(40)),
        (percent(40), percent(90)),
        (percent(25), 0),
        (0, percent(90)),
    ];
    let mut mappers: [Mapper; 4] = std::array::from_fn(|_| Mapper::new(&layout, tuning.clone()));
    for (slot, (lt, rt)) in plans.into_iter().enumerate() {
        let axes = partial_axes(lt, rt);
        let sample = mappers[slot].update(&frame(0, axes), 0, 0);
        assert_eq!(sample.buttons, 0, "slot {slot}");
        assert_eq!(sample.layer, 0, "slot {slot}");
        assert_passthrough(sample.axes, axes);
    }

    let again = mappers[0].update(&frame(0, partial), 0, 10);
    assert_passthrough(again.axes, partial);
    let other = mappers[3].update(&frame(0, partial_axes(0, percent(90))), 0, 10);
    assert_eq!(other.axes[4], 0);
    assert_eq!(other.axes[5], percent(90));
    assert_ne!(other.axes[5], i16::MAX);
}

#[test]
#[ignore = "explicit timing smoke; no duration cutoff"]
fn timing_smoke() {
    let (layout, _) = shift_layout();
    let tuning = Tuning::default();
    let mut mappers: [Mapper; 4] = std::array::from_fn(|_| Mapper::new(&layout, tuning.clone()));
    let travel = percent(90);
    let frames = [
        blank(),
        frame(input_bit("a"), partial_axes(travel, travel)),
        frame(
            input_bit("r4") | input_bit("a") | input_bit("x"),
            partial_axes(travel, percent(40)),
        ),
        frame(input_bit("b"), [0; 6]),
    ];
    let started = std::time::Instant::now();
    for step in 0..4_096u64 {
        let sample_frame = &frames[(step as usize) & 3];
        let ms = std::hint::black_box(step.saturating_mul(25));
        for mapper in &mut mappers {
            std::hint::black_box(mapper.update(std::hint::black_box(sample_frame), 0, ms));
        }
    }
    std::hint::black_box(started.elapsed());
}

fn shift_layout() -> (Layout, usize) {
    let mut layout = Layout::default();
    let layer = layout
        .add_layer("Shift", idx("r4"), false, 200)
        .expect("hold layer");
    let output = layout.binding(0, idx("b")).output;
    layout.set_binding(
        layer,
        idx("a"),
        Binding {
            output,
            also: 0,
            mode: Mode::Rapid,
            rate: 10,
            delay_ms: 0,
        },
    );
    (layout, layer)
}

fn idx(name: &str) -> usize {
    INPUTS
        .iter()
        .position(|item| *item == name)
        .unwrap_or_else(|| panic!("missing input {name}"))
}

fn input_bit(name: &str) -> u64 {
    1u64 << idx(name)
}

fn output_bit(layout: &Layout, layer: usize, name: &str) -> u64 {
    let output = layout.binding(layer, idx(name)).output;
    assert!(
        (1..64).contains(&output),
        "{name} has no stock output on layer {layer}"
    );
    1u64 << output
}

fn percent(pct: u8) -> i16 {
    (i32::from(pct) * i32::from(i16::MAX) / 100) as i16
}

fn partial_axes(left: i16, right: i16) -> [i16; 6] {
    [
        left,
        left.saturating_neg(),
        right,
        right.saturating_neg(),
        left,
        right,
    ]
}

fn blank() -> Frame {
    frame(0, [0; 6])
}

fn frame(buttons: u64, axes: [i16; 6]) -> Frame {
    Frame {
        buttons,
        stick_sensors: 0,
        axes,
        battery: 0,
        gyro: [0.0; 3],
        gyro_ns: None,
        pads: [None, None],
    }
}

fn assert_sticks(actual: [i16; 6], expected: [i16; 6]) {
    for index in 0..4 {
        let delta = i32::from(actual[index]) - i32::from(expected[index]);
        assert!(
            delta.abs() <= 1,
            "stick {index}: expected {}, got {}",
            expected[index],
            actual[index]
        );
    }
}

fn assert_passthrough(actual: [i16; 6], expected: [i16; 6]) {
    assert_sticks(actual, expected);
    assert_eq!(actual[4], expected[4], "left trigger");
    assert_eq!(actual[5], expected[5], "right trigger");
    for index in 4..6 {
        if expected[index] != i16::MAX {
            assert_ne!(
                actual[index],
                i16::MAX,
                "trigger {index} slammed from {} to max",
                expected[index]
            );
        }
    }
}

fn assert_slot(sample: &Sample, baseline: &Sample, slot: usize) {
    assert_eq!(sample.buttons, baseline.buttons, "slot {slot} buttons");
    assert_eq!(sample.axes, baseline.axes, "slot {slot} axes");
    assert_eq!(sample.layer, baseline.layer, "slot {slot} layer");
    assert_eq!(sample.pulses, baseline.pulses, "slot {slot} pulses");
    assert_eq!(
        sample.repeating, baseline.repeating,
        "slot {slot} repeating"
    );
}

fn assert_other_slots(
    slots: &mut [Mapper; 4],
    frames: &[Frame; 4],
    baselines: &[Sample; 3],
    ms: u64,
) {
    for slot in 1..4 {
        let sample = slots[slot].update(&frames[slot], 0, ms);
        assert_slot(&sample, &baselines[slot - 1], slot);
    }
}

#[test]
fn direction_override_only_consumes_its_own_stick_in_the_active_layer() {
    let (mut layout, layer) = shift_layout();
    layout.set_binding(layer, idx("ls-right"), layout.binding(0, idx("a")));
    let mut mapper = Mapper::new(&layout, Tuning::default());
    let axes = [32767, 0, 16000, 0, 0, 0];
    let frame = frame(0, axes);
    assert_eq!(mapper.update(&frame, 0, 0).axes[0], 32767);
    let key = 1 << layout.shortcut(layer).unwrap().0;
    mapper.update(&frame, key, 10);
    let mapped = mapper.update(&frame, key, 210);
    assert_eq!(mapped.layer, layer);
    assert_eq!(mapped.axes[0], 0);
    assert!(mapped.axes[2] > 15000);
    assert_ne!(mapped.buttons & output_bit(&layout, 0, "a"), 0);
    assert_eq!(mapper.update(&frame, 0, 220).axes[0], 32767);
}

#[test]
fn only_reachable_clicks_from_the_current_set_can_return_to_play() {
    use padrelay::{actions::EDITOR, engine::Binding, layout::Layout};
    let mut layout = Layout::default();
    let open = Binding {
        output: EDITOR,
        ..Binding::default()
    };
    for button in [4, 10, 22, 24, 28, 31, 35] {
        layout.set_digital(0, button, open);
    }
    let focus = layout.add_layer("Focus", 4, false, 0).unwrap();
    let shift = layout.add_layer("Shift", 10, true, 250).unwrap();
    layout.set_digital(shift, 15, open);
    layout.set_digital(shift, 10, Default::default());
    assert_eq!(layout.return_buttons(0), 1 << 10);
    assert_eq!(layout.return_buttons(focus), 1 << 10);
    assert_eq!(layout.return_buttons(shift), 1 << 15);
}

#[test]
fn a_held_trigger_does_not_retrigger_on_an_unrelated_controller_event() {
    use padrelay::{input::Frame, layout::Layout, runtime::capture_buttons};
    let mut layout = Layout::default();
    let mut trigger = layout.axis(0, 2);
    trigger.threshold = 90;
    layout.set_axis(0, 2, trigger).unwrap();
    let mut press = Frame::default();
    press.axes[4] = 28000;
    let soft = capture_buttons(&layout, 0, &press, 0);
    assert_eq!(soft, 1 << 24);
    press.axes[4] = 31000;
    let full = capture_buttons(&layout, 0, &press, soft);
    assert_eq!(full, 1 << 22);
    press.axes[4] = 29000;
    press.buttons = 1 << 10;
    let next = capture_buttons(&layout, 0, &press, full);
    assert_eq!(next & !full, 1 << 10);
    assert_eq!(next, full | 1 << 10);
}

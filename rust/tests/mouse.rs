//! Motion is measured in relative mouse counts before OS or game acceleration.
use padrelay::{
    axis::{Axis, Curve, Target},
    calibration::{Calibration, GyroBias},
    input::Frame,
    layout::Layout,
    runtime::Mapper,
};

fn pointer(index: usize, sensitivity: u16) -> Axis {
    Axis {
        target: Target::Mouse,
        sensitivity,
        ..Axis::stock(index)
    }
}

fn mapper(index: usize, axis: Axis) -> Mapper {
    let mut layout = Layout::default();
    layout.set_axis(0, index, axis).unwrap();
    Mapper::from_layout(&layout)
}

fn swipe(axis: Axis, start: f32, travel: f32, reports: u64, step_ms: u64) -> i32 {
    let mut m = mapper(5, axis);
    let mut frame = Frame::default();
    let mut total = 0;
    for step in 0..=reports {
        frame.pads[1] = Some((start + travel * step as f32 / reports as f32, 0.5));
        let [x, y] = m.update(&frame, 0, step * step_ms).motion;
        assert_eq!(y, 0);
        total += x;
    }
    total
}

#[test]
fn either_touchpad_can_drive_either_stick_while_the_other_swipes() {
    for side in [0, 1] {
        for (target, index) in [(Target::LeftStick, 0), (Target::RightStick, 2)] {
            let mut layout = Layout::default();
            let pad = 4 + side;
            let other = 1 - side;
            layout
                .change_axis(
                    0,
                    pad,
                    Axis {
                        target,
                        ..Axis::stock(pad)
                    },
                )
                .unwrap();
            layout
                .change_axis(
                    0,
                    other + 4,
                    Axis {
                        deadzone: 0,
                        ..pointer(other + 4, 100)
                    },
                )
                .unwrap();
            let mut mapper = Mapper::from_layout(&layout);
            let mut frame = Frame::default();
            frame.pads[side] = Some((1., 0.5));
            frame.pads[other] = Some((0.25, 0.75));
            let first = mapper.update(&frame, 0, 0);
            assert_eq!(first.axes[index], i16::MAX);
            assert_eq!(first.motion, [0, 0]);
            frame.pads[other] = Some((0.5, 0.625));
            frame.pads[side] = Some((0.5, 0.));
            let moving = mapper.update(&frame, 0, 4);
            assert_eq!(moving.axes[index + 1], i16::MIN);
            assert_eq!(moving.motion, [200, -100]);
            assert_eq!(moving.buttons, 0);
            let released = mapper.update(&Frame::default(), 0, 8);
            assert_eq!(released.axes, [0; 6]);
            assert_eq!(released.motion, [0; 2]);
        }
    }
}

#[test]
fn trackpad_swipes_have_the_same_travel_at_the_center_and_edges() {
    for gain in [100, 200] {
        let travel = [0., 0.4375, 0.875].map(|start| swipe(pointer(5, gain), start, 0.125, 25, 4));
        for counts in travel {
            assert!((counts - i32::from(gain)).abs() <= 2, "{gain}%: {travel:?}");
        }
    }
}

#[test]
fn high_sensitivity_does_not_flatten_the_outer_trackpad() {
    let axis = Axis {
        deadzone: 0,
        ..pointer(5, 300)
    };
    assert_eq!(swipe(axis, 1.0, -0.125, 16, 4), -300);
}

#[test]
fn finger_noise_is_rejected_but_sub_count_swipes_accumulate() {
    let axis = pointer(5, 300);
    let mut m = mapper(5, axis);
    let mut f = Frame::default();
    for ms in 0..=100 {
        let offset = [0., 0.0005, -0.0005][ms % 3];
        f.pads[1] = Some((0.5 + offset, 0.5 - offset));
        assert_eq!(m.update(&f, 0, ms as u64).motion, [0; 2]);
    }
    // The individual steps are much smaller than the noise band.
    for reports in [1, 25, 500, 2000] {
        let travel = swipe(axis, 0.5, 0.125, reports, 1);
        assert!((travel - 298).abs() <= 1, "{reports} reports: {travel}");
    }
}

#[test]
fn swipe_curves_follow_speed_and_inversion_across_the_pad() {
    for (curve, expected) in [
        (Curve::Linear, 100),
        (Curve::Precision, 25),
        (Curve::Aggressive, 200),
    ] {
        let axis = Axis {
            deadzone: 0,
            invert_x: true,
            curve,
            ..pointer(5, 100)
        };
        // One pad width per second at different report rates.
        for (reports, ms) in [(25, 5), (125, 1)] {
            for start in [0., 0.4375, 0.875] {
                let x = swipe(axis, start, 0.125, reports, ms);
                assert!((x + expected).abs() <= 1, "{curve:?} at {start}: {x}");
            }
        }
    }
}

#[test]
fn stick_mouse_sensitivity_scales_even_at_full_travel() {
    let mut m = mapper(1, pointer(1, 200));
    let f = Frame {
        axes: [0, 0, i16::MAX, 0, 0, 0],
        ..Frame::default()
    };
    assert_eq!(m.update(&f, 0, 0).motion, [0, 0]);
    assert_eq!(m.update(&f, 0, 10).motion, [20, 0]);
}

#[test]
fn stick_mouse_integrates_the_held_velocity_up_to_a_reversal_or_release() {
    let mut sparse = mapper(1, pointer(1, 100));
    let mut busy = mapper(1, pointer(1, 100));
    let mut f = Frame::default();
    let mut held = [0; 2];
    let mut polled = [0; 2];
    for ms in 0..=20 {
        f.axes[2] = match ms {
            0..10 => i16::MAX,
            10..20 => i16::MIN,
            _ => 0,
        };
        let bin = usize::from(ms > 10);
        if ms % 10 == 0 {
            held[bin] += sparse.update(&f, 0, ms).motion[0];
        }
        polled[bin] += busy.update(&f, 0, ms).motion[0];
    }
    assert_eq!(held, [10, -10], "batched stick events");
    assert_eq!(polled, held, "extra polls cannot change travel");
    assert_eq!(sparse.update(&f, 0, 30).motion, [0; 2]);
    f.axes[2] = i16::MAX;
    assert_eq!(sparse.update(&f, 0, 32).motion, [0; 2]);
    f.axes[2] = 0;
    assert_eq!(sparse.update(&f, 0, 500).motion, [0; 2], "stale release");
}

fn turn(axis: Axis, rate: [f32; 2], step_ms: u64, duration_ms: u64) -> [i32; 2] {
    let mut m = mapper(6, axis);
    let mut frame = Frame {
        gyro: [-rate[1], -rate[0], 0.],
        ..Frame::default()
    };
    let mut counts = [0; 2];
    for step in 0..=duration_ms / step_ms {
        let ms = step * step_ms;
        frame.gyro_ns = Some((ms + 1) * 1_000_000);
        let [x, y] = m.update(&frame, 0, ms).motion;
        counts[0] += x;
        counts[1] += y;
    }
    counts
}

#[test]
fn slow_deliberate_gyro_aim_gets_through_the_default_noise_filter() {
    let s = pointer(6, 100);
    assert_eq!(turn(s, [0.003, -0.002], 4, 2000), [0, 0]);
    let [x, y] = turn(s, [0.08, 0.04], 4, 1000);
    assert!((x - 16).abs() <= 1 && (y - 8).abs() <= 1, "{x}, {y}");
}

#[test]
fn gyro_filter_fades_in_radially_and_respects_calibration_and_inversion() {
    let axis = Axis {
        invert_y: true,
        ..pointer(6, 100)
    };
    assert!((axis.gyro_deadzone_rad().to_degrees() - 1.).abs() < 1e-5);
    let d = 1_f32.to_radians();
    assert_eq!(turn(axis, [0.6 * d, 0.6 * d], 4, 4000), [0, 0]);
    let [x, y] = turn(axis, [1.2 * d, 0.9 * d], 4, 4000);
    // At 1.5 degrees/sec the fade is at 50%, even for a diagonal.
    assert!((x - 8).abs() <= 1 && (y + 6).abs() <= 1, "{x}, {y}");
    let cal = Calibration {
        gyro: GyroBias {
            pitch: 0.05,
            yaw: -0.1,
            roll: 0.02,
        },
        ..Calibration::default()
    };
    let mut m = mapper(6, axis);
    let mut f = Frame {
        gyro: [0.05, -0.1, 0.02],
        ..Frame::default()
    };
    for step in 0..1000 {
        f.gyro_ns = Some((step + 1) * 4_000_000);
        assert_eq!(m.update(&cal.for_mapping(&f), 0, step * 4).motion, [0; 2]);
    }
}

#[test]
fn invalid_motion_cannot_poison_following_reports() {
    let mut m = mapper(6, pointer(6, 200));
    let mut f = Frame::default();
    for (i, rate) in [0., f32::NAN, f32::INFINITY, -f32::MAX, -8.]
        .into_iter()
        .enumerate()
    {
        f.gyro_ns = Some((i as u64 + 1) * 10_000_000);
        f.gyro = [0., rate, 0.];
        let motion = m.update(&f, 0, 10 * i as u64).motion;
        assert_eq!(motion, [if i == 4 { 32 } else { 0 }, 0]);
    }
}

#[test]
fn linear_gyro_tracks_angle_at_different_speeds_and_sample_rates() {
    // Turn through 0.8 rad horizontally and 0.2 rad vertically each time.
    for gain in [100, 200] {
        let axis = Axis {
            deadzone: 0,
            ..pointer(6, gain)
        };
        for (speed, ms) in [(1.0, 800), (2.0, 400), (4.0, 200), (8.0, 100)] {
            for step in [1, 2, 4, 10] {
                let [x, y] = turn(axis, [speed, speed / 4.], step, ms);
                let expected = 160 * i32::from(gain) / 100;
                assert!(
                    (x - expected).abs() <= 1 && (y - expected / 4).abs() <= 1,
                    "{speed} rad/s at {gain}% over {ms} ms, every {step} ms: {x}, {y}"
                );
            }
        }
    }
}

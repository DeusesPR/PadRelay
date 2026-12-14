use super::super::{locate, locate_live};
use super::*;
use slint::{Color, Rgba8Pixel};

fn pose(dx: i32, dy: i32) -> Position {
    Position {
        dx,
        dy,
        active: dx != 0 || dy != 0,
        clicked: false,
    }
}

#[test]
fn a_click_shortens_the_stem_without_changing_the_direction() {
    for x in [321., 479.] {
        for (dx, dy) in [(0, 0), (100, 0), (0, -100), (-53, 75), (90, 90)] {
            let raised = Stick::project(x, &pose(dx, dy));
            let pushed = Stick::project(
                x,
                &Position {
                    clicked: true,
                    ..pose(dx, dy)
                },
            );
            assert!((raised.face - pushed.face - raised.normal * CLICK_TRAVEL).length() < 0.0001);
            assert!((raised.normal - pushed.normal).length() < 0.00001);
            assert!(pushed.light < raised.light);
            for (u, v) in pushed.outline() {
                assert!(pushed.rim(Point::new(u, v)).abs() < 0.001);
            }
        }
    }
}

#[test]
fn projected_grip_keeps_the_circular_gate_and_fits_its_patch() {
    for &(id, cx, cy) in &FRONT {
        if !matches!(id, 6 | 7) {
            continue;
        }
        for dx in (-100..=100).step_by(5) {
            for dy in (-100..=100).step_by(5) {
                let grip = Stick::project(cx as f32, &pose(dx, dy));
                let len2 = grip.normal.dot(grip.normal) + grip.facing * grip.facing;
                assert!((len2 - 1.).abs() < 0.00001);
                assert!(grip.facing > 0.7);
                let (pitch, front) = PITCH.sin_cos();
                let cos = front * grip.facing - pitch * grip.normal.y;
                let extent = (dx as f32).hypot(dy as f32).min(100.) / 100.;
                assert!((cos - (TRAVEL * extent).cos()).abs() < 0.00001);
                assert!(grip.rim(Point::new(cx as f32, cy as f32)) > 0.);
                for (x, y) in grip.outline() {
                    assert!(grip.rim(Point::new(x, y)).abs() < 0.001);
                    assert!((x - cx as f32).abs() < 54. && (y - cy as f32).abs() < 54.);
                }
            }
        }
    }
}

#[test]
fn pointer_tracks_the_cap_and_keeps_the_socket_clickable() {
    for (id, edge, socket) in [(6, 276., 345.), (7, 524., 455.)] {
        let index = FRONT.iter().position(|p| p.0 == id).unwrap() as i32;
        assert_ne!(locate(true, edge, 141.), index);
        for x in [edge, socket] {
            assert_eq!(
                locate_live(
                    true,
                    x,
                    141.,
                    pose(-100, 0),
                    pose(100, 0),
                    Default::default()
                ),
                index
            );
        }
        assert_ne!(
            locate_live(true, edge, 141., pose(0, 0), pose(0, 0), Default::default()),
            index
        );
        assert_eq!(
            locate_live(
                false,
                edge,
                141.,
                pose(-100, 0),
                pose(100, 0),
                Default::default()
            ),
            locate(false, edge, 141.)
        );
    }
}

fn marks(size: i32) -> Pen {
    Pen {
        width: size,
        height: size,
        weight: (size as f32 / 56.).max(1.5),
        tint: Color::from_rgb_u8(255, 0, 0),
    }
}

#[test]
fn only_the_rim_receives_ink_and_changing_poses_preserves_the_original() {
    let mut buffer = SharedPixelBuffer::new(256, 144);
    buffer.make_mut_slice().fill(Rgba8Pixel {
        r: 60,
        g: 60,
        b: 60,
        a: 255,
    });
    let original = Image::from_rgba8_premultiplied(buffer.clone());
    for (index, &(id, cx, cy)) in FRONT.iter().enumerate() {
        if !matches!(id, 6 | 7) {
            continue;
        }
        for size in [32, 97, 112, 224, 512] {
            for (dx, dy) in [(-100, -100), (100, 0), (0, 100), (100, 100)] {
                let pos = pose(dx, dy);
                let grip = Stick::project(cx as f32, &pos);
                let pen = marks(size);
                let radius = pen.weight / 2. + 0.5;
                let scale = size as f32 / 112.;
                let image = render(index as i32, pos, original.clone(), pen);
                let layer = image.to_rgba8_premultiplied().unwrap();
                assert_eq!(layer.as_slice()[0].a, 0);
                let mut covered = 0;
                for (i, px) in layer.as_slice().iter().enumerate() {
                    if px.r <= px.g.saturating_add(12) {
                        continue;
                    }
                    let x = (i as i32 % size) as f32;
                    let y = (i as i32 / size) as f32;
                    let pt = Point::new(
                        cx as f32 + (x + 0.5) / scale - 56.,
                        cy as f32 + (y + 0.5) / scale - 56.,
                    );
                    assert!(
                        grip.rim(pt).abs() * scale <= radius + 0.001,
                        "unexpected fill at {x},{y}"
                    );
                    covered += 1;
                }
                assert!(covered > size, "missing rim");
            }
        }
    }
    assert_eq!(
        original.to_rgba8_premultiplied().unwrap().as_slice(),
        buffer.as_slice()
    );
}

#[test]
fn invalid_geometry_and_non_stick_inputs_are_ignored() {
    let index = FRONT.iter().position(|p| p.0 == 6).unwrap() as i32;
    let photo = |size| Image::from_rgba8_premultiplied(SharedPixelBuffer::new(size, size));
    let invalid = |id, src, pen| assert_eq!(render(id, pose(100, 100), src, pen).size().width, 0);
    invalid(-1, photo(16), marks(112));
    invalid(0, photo(16), marks(112));
    invalid(index, photo(15), marks(112));
    invalid(index, photo(16), marks(0));
    invalid(index, photo(16), marks(513));
    invalid(
        index,
        photo(16),
        Pen {
            height: 512,
            ..marks(1)
        },
    );
}

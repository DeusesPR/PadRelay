use super::super::{
    Point, Region,
    motion::{Motion, render},
};
use super::*;
use crate::editor::photo::{locate, locate_live};
use crate::ui::Pen;
use slint::Color;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

#[test]
fn projection_keeps_the_seam_fixed_and_round_trips_the_whole_rim() {
    SHAPES.with(|sides| {
        for (i, &(id, x, _)) in REAR.iter().enumerate() {
            for depth in [0.08, 0.15, 0.47, 0.7, 0.99, 1.] {
                let Some(l) = Lever::new(id, depth) else {
                    continue;
                };
                let pivot = (x as f32, l.hinge(x as f32));
                assert_eq!(l.project(pivot), pivot);
                let mut drop = 0f32;
                for &p in &sides[0][i].polygon {
                    let (x, y) = l.project(p);
                    let (u, v) = l.source(x, y);
                    assert!((u - p.0).abs() < 0.0001 && (v - p.1).abs() < 0.0001);
                    assert!(y >= p.1 && (x - p.0).abs() < 5.);
                    drop = drop.max(y - p.1);
                    let mate = Lever::new(
                        if l.trigger {
                            id ^ 1
                        } else if id % 2 == 1 {
                            id + 1
                        } else {
                            id - 1
                        },
                        depth,
                    )
                    .unwrap();
                    let (mx, my) = mate.project((800. - p.0, p.1));
                    assert!((x + mx - 800.).abs() < 0.0002 && (my - y).abs() < 0.0002);
                }
                if depth == 1. {
                    assert!(
                        if l.trigger {
                            (8.0..11.).contains(&drop)
                        } else {
                            (3.0..3.5).contains(&drop)
                        },
                        "{id} moved {drop}"
                    );
                }
            }
        }
    });
    for depth in [0., -0.8, f32::NAN, f32::INFINITY] {
        assert!(Lever::new(22, depth).is_none());
    }
}

#[test]
fn a_point_on_the_descending_tip_follows_the_corresponding_control() {
    let full = Position {
        active: true,
        clicked: false,
        dx: 100,
        dy: 0,
    };
    let idle = Position::default();
    for (id, x, y) in [
        (23, 245., 74.),
        (22, 555., 74.),
        (15, 237., 275.),
        (16, 563., 275.),
        (17, 220., 354.),
        (18, 580., 354.),
    ] {
        let left = if id == 22 { &full } else { &idle };
        let right = if id == 23 { &full } else { &idle };
        let pose = Paddles {
            r4: f32::from(id == 15),
            l4: f32::from(id == 16),
            r5: f32::from(id == 17),
            l5: f32::from(id == 18),
        };
        let picked = locate_live(false, x, y, left.clone(), right.clone(), pose.clone());
        assert!(
            picked >= 0 && REAR[picked as usize].0 == id,
            "{id} at {x},{y}"
        );
        assert!(hit(x, y, &full, &full, pose).is_some());
        assert!(hit(x, y, &idle, &idle, Paddles::default()).is_none());
        if id >= 22 {
            assert_eq!(locate(false, x, y), -1);
        }
    }
}

#[test]
fn settling_paddles_keep_four_independent_hit_regions() {
    // Target a point just inside the lower edge of each moving surface.
    // Rotating the depths catches poses shared across slots.
    SHAPES.with(|sides| {
        let idle = Position::default();
        let mut travel = [0.12, 0.39, 0.65, 0.94];
        for _ in 0..4 {
            let [r4, l4, r5, l5] = travel;
            let pose = Paddles { r4, l4, r5, l5 };
            for (index, &(id, cx, _)) in REAR
                .iter()
                .enumerate()
                .filter(|(_, c)| matches!(c.0, 15..=18))
            {
                let region = &sides[0][index];
                let x = cx as f32;
                let bottom = region.cap.top + region.cap.tall;
                let y = (0..(region.cap.tall * 10.).ceil() as usize)
                    .map(|step| bottom - step as f32 / 10.)
                    .find(|&y| region.distance(x, y) < 0.)
                    .unwrap();
                let point = Lever::new(id, travel[id - 15]).unwrap().project((x, y));
                assert_eq!(
                    hit(point.0, point.1, &idle, &idle, pose.clone()),
                    Some(index as i32)
                );
                assert_eq!(
                    hit(point.0, point.1, &idle, &idle, Paddles::default()),
                    None
                );
            }
            travel.rotate_left(1);
        }
    });
}

#[test]
fn movement_tints_only_the_projected_rim_and_stays_inside_a_small_patch() {
    let mut pixels = SharedPixelBuffer::new(800, 450);
    pixels.make_mut_slice().fill(Rgba8Pixel {
        r: 79,
        g: 79,
        b: 79,
        a: 255,
    });
    let original = Image::from_rgba8_premultiplied(pixels);
    SHAPES.with(|sides| {
        for (index, &(id, x, y)) in REAR.iter().enumerate() {
            if !matches!(id, 15..=18 | 22 | 23) {
                continue;
            }
            for width in [320, 633, 800, 997, 1919, 2880] {
                let scale = width as f32 / 800.;
                let depth = if width % 2 == 1 { 0.45 } else { 1. };
                let lever = Lever::new(id, depth).unwrap();
                let region = &sides[0][index];
                let pen = Pen {
                    width,
                    height: width * 9 / 16,
                    weight: (2. * scale).max(1.5),
                    tint: Color::from_rgb_u8(255, 0, 0),
                };
                let overlay = render(false, index as i32, depth, original.clone(), pen.clone());
                let patch = overlay.graphic.to_rgba8_premultiplied().unwrap();
                let (w, h) = (patch.width() as usize, patch.height() as usize);
                assert!(w * h < (width * width / 32) as usize);
                let start_x = overlay.left + region.cap.left * scale;
                let start_y = overlay.top + region.cap.top * scale;
                let mut count = 0;
                for (i, p) in patch.as_slice().iter().enumerate() {
                    if p.r <= p.g.saturating_add(8) {
                        continue;
                    }
                    let (col, row) = (i % w, i / w);
                    assert!(
                        col > 0 && col + 1 < w && row > 0 && row + 1 < h,
                        "clipped {id} at {width}"
                    );
                    let ax = (start_x + col as f32 + 0.5) / scale;
                    let ay = (start_y + row as f32 + 0.5) / scale;
                    let (u, v) = lever.source(ax, ay);
                    let d = region.distance(u, v).abs().sqrt() * scale;
                    assert!(
                        d <= pen.weight * 0.55 + 0.85,
                        "{id} at width {width}: stray ink {d} pixels from rim"
                    );
                    count += 1;
                }
                assert!(count > w);
                let cx = (x as f32 * scale - start_x) as usize;
                let cy = (y as f32 * scale - start_y) as usize;
                let p = patch.as_slice()[cy * w + cx];
                assert_eq!(p.r, p.g);
                if id < 22 {
                    assert_eq!(p.a, 0);
                    // After release the paddle moves back into its socket.
                    // No colored rim should trail it while it settles.
                    let clear = Pen {
                        tint: Color::from_argb_u8(0, 255, 0, 0),
                        ..pen
                    };
                    let back = render(false, index as i32, depth, original.clone(), clear);
                    let pixels = back.graphic.to_rgba8_premultiplied().unwrap();
                    // The charcoal shadow is (5, 5, 6). With a grey face
                    // and transparent red pen it can only darken each
                    // channel, and red must remain identical to green.
                    assert!(pixels.as_slice().iter().all(|p| {
                        p.r == p.g && p.b.abs_diff(p.g) <= 1 && p.r <= 79 && p.b <= 79
                    }));
                }
            }
        }
    });
}

#[test]
fn line_meets_the_first_moving_edge_at_partial_and_full_travel() {
    SHAPES.with(|sides| {
        for (id, x, y) in REAR {
            if !matches!(id,15..=18|22..=25) {
                continue;
            }
            // Each trigger has two simulation labels and one physical rim.
            let real = if id >= 24 { id - 2 } else { id };
            let region = &sides[0][REAR.iter().position(|p| p.0 == real).unwrap()];
            let center = Point::new(x as f32, y as f32);
            for amount in [0.08, 0.25, 0.42, 0.7, 1.] {
                let lever = Lever::new(id, amount).unwrap();
                let shape = Motion::Lever(lever).outline(region);
                for angle in (0..360).step_by(10) {
                    let (dy, dx) = (angle as f32).to_radians().sin_cos();
                    let ray = Point::new(dx, dy);
                    let mut path = [center + ray * 128., center];
                    assert_eq!(
                        Region::trim(&shape, &mut path, Point::ZERO, 1.),
                        Some(2),
                        "{id}: depth {amount}, angle {angle}"
                    );
                    let dist = |pt: Point| {
                        let (u, v) = lever.source(pt.x, pt.y);
                        region.distance(u, v)
                    };
                    assert!(
                        dist(path[1]).abs().sqrt() < 0.025,
                        "{id}: off target at {amount}, angle {angle}"
                    );
                    assert!(dist(path[1] + ray * 0.1) > 0., "line entered {id}");
                }
            }
        }
    })
}

use super::*;

// Compare every inked pixel with a single unbroken path. Whole-pixel
// crops can differ slightly in the rasterizer's subpixel rounding.
fn ink(image: &Overlay) -> impl Iterator<Item = ((i32, i32), u8)> {
    let buf = image.graphic.to_rgba8_premultiplied().unwrap();
    let (x, y) = (image.left as i32, image.top as i32);
    let width = buf.width() as usize;
    (0..buf.as_slice().len())
        .map(move |i| {
            let a = buf.as_slice()[i].a;
            ((x + (i % width) as i32, y + (i / width) as i32), a)
        })
        .filter(|&(_, a)| a > 2)
}

fn same_line(stem: &Overlay, tip: &Overlay, reference: &Overlay) {
    use std::collections::HashMap;
    let mut original: HashMap<_, _> = ink(reference).collect();
    assert!(!original.is_empty());
    for (xy, alpha) in ink(stem).chain(ink(tip)) {
        let expected = original.remove(&xy).unwrap_or_default();
        assert!(
            alpha.abs_diff(expected) <= 5,
            "{xy:?}: {alpha}, expected {expected}"
        );
    }
    assert!(original.values().all(|&v| v <= 5), "wire has a gap");
}

#[test]
fn moving_ends_keep_the_whole_stroke() {
    SHAPES.with(|sides| {
        for (front, controls) in [(true, FRONT.as_slice()), (false, REAR.as_slice())] {
            let regions = &sides[front as usize];
            for (i, &c) in controls
                .iter()
                .enumerate()
                .filter(|(_, c)| matches!(c.0, 6 | 7 | 15..=18 | 22..=25))
            {
                let below = front || matches!(c.0, 15..=18);
                for scale in [0.68, 0.97, 1.23, 1.75, 2.4] {
                    let start = if c.1 < 400 { 120. } else { 680. };
                    let t = Trace {
                        origin_x: 1.27,
                        origin_y: -19.37,
                        scale,
                        weight: scale * 2.,
                        start_x: start * scale,
                        lane: start * scale,
                        start_y: (if below { 550. } else { -132. }) * scale,
                        elbow: (if below { 395. } else { -8. }) * scale,
                        corner: start * scale,
                        tint: slint::Color::from_rgb_u8(250, 128, 64),
                        ..Default::default()
                    };
                    let stem = render(front, i as i32, t.clone(), None);
                    for (step, (dx, dy)) in [
                        (-100, 0),
                        (-40, 85),
                        (0, -100),
                        (0, 100),
                        (100, 0),
                        (75, -75),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let p = Position {
                            dx,
                            dy,
                            active: front,
                            clicked: front && step % 2 == 1,
                        };
                        let depth = if front { 0. } else { (step + 1) as f32 / 6. };
                        let tip = render(
                            front,
                            i as i32,
                            Trace { depth, ..t.clone() },
                            Some(p.clone()),
                        );
                        let mut wire = Route::new(&t);
                        wire.finish(front, false, c, regions, controls);
                        let shape = if front {
                            stick::Stick::project(c.1 as f32, &p).outline().to_vec()
                        } else {
                            super::super::motion::Motion::new(c, depth)
                                .unwrap()
                                .outline(&regions[i])
                        };
                        same_line(&stem, &tip, &wire.render(&t, &shape, None));
                        let size = tip.graphic.size();
                        assert!(
                            size.width as f32 <= scale * 112. + 4.
                                && size.height as f32 <= scale * 112. + 4.
                        );
                    }
                }
            }
        }
    })
}

fn check(front: bool, index: usize, lateral: bool, entry: Point) {
    SHAPES.with(|sides| {
        let regions = &sides[front as usize];
        let controls = if front {
            FRONT.as_slice()
        } else {
            REAR.as_slice()
        };
        let target = controls[index];
        let mut wire = Route::new(&Trace {
            start_x: entry.x,
            start_y: entry.y,
            lane: entry.x,
            corner: entry.x,
            elbow: entry.y,
            scale: 1.,
            lateral,
            ..Default::default()
        });
        wire.finish(front, lateral, target, regions, controls);
        let hit = Region::trim(
            &regions[index].polygon,
            &mut wire.knots[..wire.count],
            Point::ZERO,
            1.,
        )
        .unwrap_or_else(|| panic!("wire missed {target:?} from {entry:?}"));
        for (i, r) in regions.iter().enumerate() {
            let other = controls[i].0;
            if !r.pickable || index == i || matches!(target.0, 24 | 25) && other + 2 == target.0 {
                continue;
            }
            let mut knots = wire.knots;
            assert!(
                Region::trim(&r.polygon, &mut knots[..hit], Point::ZERO, 1.).is_none(),
                "wire for {target:?} crossed {other} from {entry:?} on {}: {:?}",
                if front { "front" } else { "back" },
                &wire.knots[..hit]
            );
        }
    });
}

#[test]
fn callouts_clear_neighboring_controls_from_their_label_rails() {
    // This line enters the Steam button exactly at a shared vertex.
    check(true, 2, true, Point::new(800., -202.));
    for (front, controls) in [(true, FRONT.as_slice()), (false, REAR.as_slice())] {
        for (index, &(id, x, _)) in controls.iter().enumerate() {
            let lower = if front {
                matches!(id, 6 | 7 | 19..=21)
            } else {
                matches!(id, 15..=18 | 28 | 29)
            };
            let right = x > 400 || id == 10;
            for fraction in (0..=480).step_by(20) {
                let x = if x == 400 {
                    400.
                } else if right {
                    880. - fraction as f32
                } else {
                    fraction as f32 - 80.
                };
                for y in if lower {
                    [391., 450., 560.]
                } else {
                    [-80., 10., 22.]
                } {
                    check(front, index, false, Point::new(x, y));
                }
            }
            // The side columns appear in the full-width layout and the
            // compact face-button diamonds. Their heights vary independently.
            let ys = if front {
                match id {
                    4 | 5 | 8..=10 => -240..=200,
                    6 | 7 | 19..=21 => 225..=702,
                    _ => 65..=380,
                }
            } else {
                match id {
                    4 | 5 | 22..=25 => -190..=230,
                    15 | 16 => 168..=295,
                    _ => 225..=702,
                }
            };
            for x in [-360., 0., 83.] {
                let x = if right { 800. - x } else { x };
                for y in ys.clone().step_by(10) {
                    check(front, index, true, Point::new(x, y as f32));
                }
            }
        }
    }
}

#[test]
fn invalid_callouts_are_empty() {
    for (index, scale) in [(-1, 1.), (0, 0.), (0, f32::NAN), (i32::MAX, 1.)] {
        let image = render(
            true,
            index,
            Trace {
                weight: 1.5,
                scale,
                ..Default::default()
            },
            None,
        );
        assert_eq!(image.graphic.size().width, 0);
    }
}

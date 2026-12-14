//! Keep the link out of nearby controls. Label spacing changes with DPI and
//! window size, but the gaps between the buttons in a photo stay fixed.
use super::{Command, Control, FRONT, Point, REAR, Region, SHAPES, XY, highlight, stick};
use crate::ui::{Overlay, Pen, Position, Trace};
use zeno::Mask;

pub(super) fn render(front: bool, index: i32, t: Trace, pose: Position) -> Overlay {
    let controls = if front {
        FRONT.as_slice()
    } else {
        REAR.as_slice()
    };
    let Some(&control) = controls.get(index as usize) else {
        return Overlay::default();
    };
    if !t.scale.is_finite() || t.scale <= 0. || !t.weight.is_finite() || t.weight <= 0. {
        return Overlay::default();
    }
    SHAPES.with(|sides| {
        let regions = &sides[front as usize];
        let tilted;
        let moved;
        let shape = if front && matches!(control.0, 6 | 7) && pose.active {
            tilted = stick::Stick::project(control.1 as f32, &pose).outline();
            &tilted[..]
        } else if !front && let Some(lever) = super::lever::Lever::new(control.0, t.depth) {
            moved = lever.outline(&regions[index as usize]);
            moved.as_slice()
        } else {
            regions[index as usize].polygon.as_slice()
        };
        let mut wire = Route::new(&t);
        wire.finish(front, t.lateral, control, regions, controls);
        wire.render(&t, shape)
    })
}

#[derive(Debug)]
struct Route {
    knots: [Point; 8],
    count: usize,
}

impl Route {
    fn new(t: &Trace) -> Self {
        let origin = Point::new(t.origin_x, t.origin_y);
        let local = |x, y| (Point::new(x, y) - origin) * t.scale.recip();
        let mut path = Self {
            knots: [Point::ZERO; 8],
            count: 0,
        };
        path.push(local(t.start_x, t.start_y));
        path.push(local(t.lane, t.start_y + t.turn));
        let mut edge = local(t.corner, t.elbow);
        // On the top and bottom rails the first turn must happen
        // before entering the row of bumpers or rear paddles.
        if !t.lateral {
            edge.y = if path.knots[0].y < 225. {
                edge.y.min(22.)
            } else {
                edge.y.max(391.)
            };
        }
        path.push(edge);
        path
    }
    fn push(&mut self, p: Point) {
        if self.count == 0 || self.knots[self.count - 1] != p {
            self.knots[self.count] = p;
            self.count += 1;
        }
    }

    fn finish(
        &mut self,
        front: bool,
        lateral: bool,
        (id, x, y): Control,
        regions: &[Region],
        controls: &[Control],
    ) {
        let goal = Point::new(x as f32, y as f32);
        let edge = self.knots[self.count - 1];
        let right = if x == 400 { edge.x > 400. } else { x > 400 };
        let at = |x, y| Point::new(if right { 800. - x } else { x }, y);
        let from = if lateral {
            let hx = edge.x + (goal.x - edge.x) * 0.22;
            Point::new(if right { hx.max(696.) } else { hx.min(104.) }, edge.y)
        } else {
            edge
        };
        self.push(from);
        let clear = |to| {
            regions.iter().zip(controls).all(|(r, &(other, _, _))| {
                !r.pickable
                    || other == id
                    || other + 2 == id && matches!(id, 24 | 25)
                    || !r.blocks(from, to)
            })
        };
        // Use a straight approach whenever possible. The optional turns
        // run through measured corridors on either half of the photograph.
        let turns: &[XY] = match (front, id) {
            (true, 6 | 7) => &[(205., 348.), (211., 194.)],
            _ if clear(goal) => &[],
            (true, 4 | 5) => &[(167., 62.)],
            (true, 8 | 9) => &[(164., 24.), (292., 24.)],
            (true, 10) => &[(164., 24.), (330., 24.)],
            (true, 14 | 2) if lateral => &[(163., 165.), (263., 168.)],
            (true, 14 | 2) => &[(287., 22.), (281., 82.)],
            (true, 11 | 3) => &[(163., 22.), (180., 78.)],
            (true, 13 | 1) => &[(163., 22.), (171., 97.)],
            (true, 12 | 0) => &[(168., 22.), (168., y as f32)],
            (true, 19) => &[(205., 365.), (400., 336.)],
            (false, 4 | 5) => &[(170., 41.)],
            (false, 22..=25) if lateral => &[(175., 85.)],
            (false, 22..=25) => &[(290., 22.), (285., 59.)],
            (false, 15 | 16) if lateral => &[(112., 201.), (202., 201.)],
            (false, 15 | 16) => &[(285., 372.), (279., 286.)],
            (false, 17 | 18) => &[(112., 367.), (185., 367.)],
            (false, 28 | 29) => &[(158., 377.)],
            _ => &[],
        };
        // Skip unnecessary corners, without cutting across the touch surface.
        let first = turns
            .iter()
            .rposition(|&(x, y)| clear(at(x, y)))
            .unwrap_or(0);
        for &(x, y) in &turns[first..] {
            self.push(at(x, y));
        }
        self.push(goal);
    }

    fn render(mut self, t: &Trace, shape: &[XY]) -> Overlay {
        let Some(n) = Region::trim(shape, &mut self.knots[..self.count], Point::ZERO, 1.) else {
            return Overlay::default();
        };
        let origin = Point::new(t.origin_x, t.origin_y);
        let points = &mut self.knots[..n];
        let mut low = Point::new(f32::INFINITY, f32::INFINITY);
        let mut high = Point::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for p in points.iter_mut() {
            *p = origin + *p * t.scale;
            if !p.x.is_finite() || !p.y.is_finite() {
                return Overlay::default();
            }
            low.x = low.x.min(p.x);
            low.y = low.y.min(p.y);
            high.x = high.x.max(p.x);
            high.y = high.y.max(p.y);
        }
        // Trim first so even a full-screen diagonal gets the smallest
        // texture that fits the visible segments and antialiased stroke.
        let halo = 0.5 * t.weight + 1.;
        let offset = Point::new((low.x - halo).floor(), (low.y - halo).floor());
        let pen = Pen {
            width: (high.x + halo - offset.x).ceil() as i32,
            height: (high.y + halo - offset.y).ceil() as i32,
            weight: t.weight,
            tint: t.tint,
        };
        let mut path = self.knots.map(|p| Command::LineTo(p - offset));
        path[0] = Command::MoveTo(self.knots[0] - offset);
        Overlay {
            graphic: highlight::draw(Mask::new(&path[..n]), &pen, None),
            left: offset.x,
            top: offset.y,
        }
    }
}

impl Region {
    // Segment vs slightly expanded control bounds, using the two box axes
    // and the segment normal as separating axes. No sampling or path search.
    fn blocks(&self, a: Point, b: Point) -> bool {
        let c = &self.cap;
        let half = Point::new(c.wide * 0.5, c.tall * 0.5);
        let center = Point::new(c.left, c.top) + half;
        let extent = half + Point::new(2., 2.);
        let d = (b - a) * 0.5;
        let diff = center - (a + d);
        diff.x.abs() <= extent.x + d.x.abs()
            && diff.y.abs() <= extent.y + d.y.abs()
            && diff.cross(d).abs() <= extent.x * d.y.abs() + extent.y * d.x.abs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                if !r.pickable || index == i || matches!(target.0, 24 | 25) && other + 2 == target.0
                {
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
                Position::default(),
            );
            assert_eq!(image.graphic.size().width, 0);
        }
    }
}

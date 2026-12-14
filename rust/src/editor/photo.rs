//! Control contours in the artwork's 800 × 450 coordinate system. The
//! outline and picking polygon share a single set of vertices. Cache the
//! shapes per UI thread, independent of the window size and display scale.
use super::{FRONT, REAR};
use crate::ui::Cap;
use std::fmt::Write;

type XY = (f32, f32);
type Control = (usize, i32, i32);

struct Region {
    cap: Cap,
    polygon: Vec<XY>,
    pickable: bool,
}

// One half of the controller. Mirror these asymmetric shapes for the
// opposite side. The thin seam between bumper and trigger stays selectable.
const SHOULDER: &[XY] = &[
    (202., 62.),
    (212., 52.),
    (225., 46.),
    (246., 41.),
    (265., 40.),
    (280., 42.),
    (272., 45.),
    (245., 48.),
    (226., 52.),
    (212., 58.),
];
const BUMPER: &[XY] = &[
    (186., 61.),
    (192., 47.),
    (201., 38.),
    (217., 30.),
    (236., 26.),
    (255., 25.),
    (270., 26.),
    (276., 30.),
    (276., 46.),
    (266., 47.),
    (257., 46.),
    (238., 46.),
    (218., 49.),
    (201., 54.),
];
const TRIGGER: &[XY] = &[
    (184., 85.),
    (184., 73.),
    (189., 61.),
    (201., 54.),
    (217., 50.),
    (238., 47.),
    (258., 47.),
    (272., 48.),
    (275., 55.),
    (272., 66.),
    (265., 67.),
    (250., 67.),
    (228., 68.),
    (209., 72.),
    (194., 81.),
];
const TOP_PADDLE: &[XY] = &[
    (232., 247.),
    (235., 233.),
    (242., 222.),
    (250., 216.),
    (260., 219.),
    (269., 230.),
    (272., 243.),
    (268., 253.),
    (260., 262.),
    (249., 273.),
    (240., 276.),
    (233., 271.),
    (232., 260.),
];
const LOW_PADDLE: &[XY] = &[
    (213., 323.),
    (217., 310.),
    (224., 300.),
    (232., 295.),
    (240., 300.),
    (243., 311.),
    (243., 328.),
    (239., 343.),
    (232., 353.),
    (224., 355.),
    (217., 349.),
    (213., 338.),
];

fn contour(points: &[XY], right: bool) -> Vec<XY> {
    // Two rounds of corner cutting, preserving the small concavities on
    // both shoulders without introducing overshoot at the seams.
    let mut result: Vec<_> = points
        .iter()
        .map(|&(x, y)| (if right { 800. - x } else { x }, y))
        .collect();
    for _ in 0..2 {
        let mut smooth = Vec::with_capacity(result.len() * 2);
        let mut a = *result.last().unwrap();
        for &b in &result {
            smooth.push((0.75 * a.0 + 0.25 * b.0, 0.75 * a.1 + 0.25 * b.1));
            smooth.push((0.25 * a.0 + 0.75 * b.0, 0.25 * a.1 + 0.75 * b.1));
            a = b;
        }
        result = smooth;
    }
    result
}

fn rounded(x: f32, y: f32, rx: f32, ry: f32, radius: f32, degrees: f32) -> Vec<XY> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let mut points = Vec::with_capacity(36);
    const SIGNS: [XY; 4] = [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)];
    for (i, (sx, sy)) in SIGNS.into_iter().enumerate() {
        for step in 0..=8 {
            let (dy, dx) = ((i * 8 + step) as f32 * std::f32::consts::PI / 16.).sin_cos();
            let u = sx * (rx - radius) + radius * dx;
            let v = sy * (ry - radius) + radius * dy;
            points.push((x + u * cos - v * sin, y + u * sin + v * cos));
        }
    }
    points
}

fn polygon((id, x, y): Control, front: bool) -> Vec<XY> {
    let (x, y) = (x as f32, y as f32);
    let mirror = x > 400.;
    let rot = if mirror { -1. } else { 1. };
    match id {
        4 | 5 => contour(if front { SHOULDER } else { BUMPER }, mirror),
        6 | 7 => rounded(x, y, 32., 32., 32., 0.),
        8 | 9 => rounded(x, y, 18., 8., 8., 0.),
        10 => rounded(x, y, 18., 18., 18., 0.),
        11 => rounded(234., 91., 15., 18., 6., 0.),
        12 => rounded(233., 134., 15., 18., 6., 0.),
        13 => rounded(210., 113., 19., 15., 6., -3.),
        14 => rounded(257., 112., 19., 15., 6., -3.),
        15 | 16 => contour(TOP_PADDLE, mirror),
        17 | 18 => contour(LOW_PADDLE, mirror),
        19 => rounded(x, y, 24., 10., 10., 0.),
        20 | 21 => rounded(x, y, 58., 57., 19., rot * 9.),
        22..=25 => contour(TRIGGER, mirror),
        28 | 29 => rounded(x, y, 21., 64., 20., rot * 11.),
        _ => rounded(x, y, 17., 16., 16., 0.),
    }
}

impl Region {
    fn new(control: Control, front: bool) -> Self {
        let points = polygon(control, front);
        let mut left = 800f32;
        let mut top = 450f32;
        let mut right = 0f32;
        let mut bottom = 0f32;
        for &(x, y) in &points {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        let mut path = String::with_capacity(points.len() * 16);
        for (i, &(x, y)) in points.iter().enumerate() {
            let cmd = if i == 0 { 'M' } else { 'L' };
            write!(path, "{cmd}{:.2} {:.2}", x - left, y - top).unwrap();
        }
        path.push('Z');
        Self {
            cap: Cap {
                left,
                top,
                wide: right - left,
                tall: bottom - top,
                commands: path.into(),
            },
            polygon: points,
            pickable: !matches!(control.0, 24 | 25),
        }
    }
    fn distance(&self, x: f32, y: f32) -> f32 {
        let c = &self.cap;
        const MARGIN: f32 = 4.;
        if !self.pickable
            || x < c.left - MARGIN
            || x > c.left + c.wide + MARGIN
            || y < c.top - MARGIN
            || y > c.top + c.tall + MARGIN
        {
            return f32::INFINITY;
        }
        let (mut a, mut inside, mut min) = (*self.polygon.last().unwrap(), false, f32::INFINITY);
        for &b in &self.polygon {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            if (a.1 > y) != (b.1 > y) && x < a.0 + dx * (y - a.1) / dy {
                inside = !inside;
            }
            let (u, v) = (x - a.0, y - a.1);
            let t = ((u * dx + v * dy) / (dx * dx + dy * dy).max(f32::EPSILON)).clamp(0., 1.);
            let (rx, ry) = (u - t * dx, v - t * dy);
            min = min.min(rx * rx + ry * ry);
            a = b;
        }
        if inside { -min } else { min }
    }
}

thread_local! {
    static SHAPES:[Vec<Region>;2]=[
        REAR.iter().map(|&p|Region::new(p,false)).collect(),
        FRONT.iter().map(|&p|Region::new(p,true)).collect(),
    ];
}
pub(super) fn cap(front: bool, index: usize) -> Cap {
    SHAPES.with(|shapes| shapes[front as usize][index].cap.clone())
}

pub(crate) fn locate(front: bool, x: f32, y: f32) -> i32 {
    SHAPES.with(|shapes| {
        let (mut best, mut row) = (16., -1);
        for (i, region) in shapes[front as usize].iter().enumerate() {
            let d = region.distance(x, y);
            if d < best {
                best = d;
                row = i as i32;
            }
        }
        row
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_photo_center_opens_its_corresponding_control() {
        for (front, points) in [(true, FRONT.as_slice()), (false, REAR.as_slice())] {
            for (i, &(id, x, y)) in points.iter().enumerate() {
                let row = locate(front, x as f32, y as f32);
                let c = cap(front, i);
                assert!(
                    c.wide > 0.
                        && c.tall > 0.
                        && c.commands.starts_with('M')
                        && c.commands.ends_with('Z')
                );
                assert_ne!(row, -1, "missing {id}");
                // Each soft-pull key uses the picture's actual trigger.
                let expect = if matches!(id, 24 | 25) { id - 2 } else { id };
                assert_eq!(points[row as usize].0, expect, "button {id}");
            }
        }
    }
    #[test]
    fn the_seam_separates_shoulder_actions_and_grips_are_tall() {
        for x in [204., 228., 255., 268.] {
            assert_eq!(REAR[locate(false, x, 43.) as usize].0, 5);
            assert_eq!(REAR[locate(false, x, 62.) as usize].0, 23);
            assert_eq!(REAR[locate(false, 800. - x, 43.) as usize].0, 4);
            assert_eq!(REAR[locate(false, 800. - x, 62.) as usize].0, 22);
        }
        for &(id, x, y) in &[
            (29, 166., 245.),
            (28, 648., 329.),
            (15, 242., 264.),
            (17, 229., 349.),
        ] {
            assert_eq!(REAR[locate(false, x, y) as usize].0, id);
        }
        for front in [true, false] {
            for (x, y) in [(400., 330.), (0., 0.), (520., 427.), (320., 75. + 30.)] {
                assert_eq!(locate(front, x, y), -1, "unexpected hit at {x} {y}");
            }
        }
    }
}

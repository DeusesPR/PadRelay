//! Control contours in the artwork's 800 × 450 coordinate system. The
//! outline and picking polygon share a single set of vertices. Cache the
//! shapes per UI thread, independent of the window size and display scale.
use super::{FRONT, REAR};
use crate::ui::{Cap, Paddles, Position};
use zeno::{Command, Point};

mod highlight;
mod lever;
mod motion;
mod stick;
mod texture;
mod wire;
pub(crate) use highlight::bind_highlights;

type XY = (f32, f32);
type Control = (usize, i32, i32);

struct Region {
    cap: Cap,
    polygon: Vec<XY>,
    path: Vec<Command>,
    pickable: bool,
    rocker: bool,
}

// One half of the controller. Mirror these asymmetric shapes for the
// opposite side. The thin seam between bumper and trigger stays selectable.
const SHOULDER: &[XY] = &[
    (202., 62.),
    (210., 54.),
    (226., 46.),
    (246., 41.),
    (265., 40.),
    (274., 41.),
    (277., 43.),
    (264., 45.),
    (245., 48.),
    (226., 52.),
    (212., 58.),
];
const BUMPER: &[XY] = &[
    (187., 60.),
    (192., 47.),
    (201., 38.),
    (217., 30.),
    (236., 26.),
    (255., 25.),
    (269., 26.),
    (275., 30.),
    (276., 42.),
    (271., 47.),
    (257., 46.),
    (238., 46.),
    (218., 49.),
    (201., 54.),
];
const TRIGGER: &[XY] = &[
    (185.5, 84.),
    (184.4, 83.1),
    (184.2, 80.5),
    (185., 72.),
    (189., 61.),
    (201., 54.),
    (217., 50.),
    (238., 47.),
    (258., 47.),
    (271., 49.),
    (274., 54.),
    (272., 64.),
    (265., 67.),
    (250., 67.),
    (228., 68.),
    (209., 72.),
    (194., 80.),
    (188., 83.3),
];
const TOP_PADDLE: &[XY] = &[
    (232., 247.),
    (235., 233.),
    (242., 222.),
    (250., 217.),
    (260., 220.),
    (268., 230.),
    (271., 242.),
    (268., 252.),
    (260., 262.),
    (249., 272.),
    (241., 275.),
    (235., 271.),
    (232., 260.),
];
const LOW_PADDLE: &[XY] = &[
    (213., 323.),
    (217., 310.),
    (224., 300.),
    (232., 296.),
    (239., 300.),
    (243., 311.),
    (243., 328.),
    (239., 343.),
    (232., 352.),
    (224., 354.),
    (217., 349.),
    (213., 338.),
];

// Match the measured contours and cubic tangents in the original Windows
// photo view (standalone/photo_shape_windows.go). Sample once in artwork
// space. The picker, outline and callout then all see the same curve.
fn contour(points: &[XY], right: bool) -> Vec<XY> {
    let n = points.len();
    let point = |i: usize| {
        let (x, y) = points[i % n];
        Point::new(if right { 800. - x } else { x }, y)
    };
    let mut result = Vec::with_capacity(4 * n);
    for i in 0..n {
        let (a, b) = (point(i), point(i + 1));
        let len = a.distance_to(b);
        let c = a + (b - point(i + n - 1)).normalize() * (len / 3.);
        let d = b + (a - point(i + 2)).normalize() * (len / 3.);
        let steps = 3.max((len / 5.).ceil() as usize);
        for j in 0..steps {
            let t = j as f32 / steps as f32;
            let u = 1. - t;
            let p = a * (u * u * u) + c * (3. * u * u * t) + d * (3. * u * t * t) + b * (t * t * t);
            result.push((p.x, p.y));
        }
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
        6 | 7 => stick::Stick::project(x, &Position::default())
            .outline()
            .to_vec(),
        8 | 9 => rounded(x, y, 18., 8., 8., 0.),
        10 => rounded(x, y, 18., 18., 18., 0.),
        11 => rounded(233.9, 91.5, 15.7, 18., 6., 0.),
        12 => rounded(233., 134., 15.7, 18., 6., 0.),
        13 => rounded(210., 113.5, 19., 15.3, 6., -3.),
        14 => rounded(257., 112., 19., 15.3, 6., -3.),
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
        let mut path = Vec::with_capacity(points.len() + 1);
        for (i, &(x, y)) in points.iter().enumerate() {
            let point = Point::new(x - left, y - top);
            path.push(if i == 0 {
                Command::MoveTo(point)
            } else {
                Command::LineTo(point)
            });
        }
        path.push(Command::Close);
        Self {
            cap: Cap {
                left,
                top,
                wide: right - left,
                tall: bottom - top,
            },
            path,
            polygon: points,
            pickable: !matches!(control.0, 24 | 25),
            rocker: matches!(control.0, 11..=14),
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

pub(crate) fn locate_live(
    front: bool,
    x: f32,
    y: f32,
    left: Position,
    right: Position,
    paddles: Paddles,
) -> i32 {
    // Keep the socket clickable even if the tilted grip no longer covers
    // it. Give the grip itself priority when it moves over another control.
    if front && (left.active || right.active) {
        for (i, &(id, cx, _)) in FRONT.iter().enumerate() {
            let pos = match id {
                6 => &left,
                7 => &right,
                _ => continue,
            };
            if pos.active && stick::Stick::project(cx as f32, pos).rim(Point::new(x, y)) >= 0. {
                return i as i32;
            }
        }
    }
    if !front
        && (paddles != Paddles::default() || left.active || right.active)
        && let Some(index) = lever::hit(x, y, &left, &right, paddles)
    {
        return index;
    }
    locate(front, x, y)
}

fn locate(front: bool, x: f32, y: f32) -> i32 {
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
                assert!(c.wide > 0. && c.tall > 0.);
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

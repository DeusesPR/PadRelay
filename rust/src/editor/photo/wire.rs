//! Keep the link out of nearby controls. Label spacing changes with DPI and
//! window size, but the gaps between the buttons in a photo stay fixed.
use super::{Command, Control, FRONT, Point, REAR, Region, SHAPES, XY, highlight, stick};
use crate::ui::{Overlay, Pen, Position, Trace};
use zeno::Mask;

pub(super) fn render(front: bool, index: i32, t: Trace, tip: Option<Position>) -> Overlay {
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
        let mut wire = Route::new(&t);
        wire.finish(front, t.lateral, control, regions, controls);
        let clip = Tile::at(&t, control, &regions[index as usize], tip.is_some());
        let tilted;
        let moved;
        let shape = if let Some(pose) = tip.filter(|p| front && p.active) {
            tilted = stick::Stick::project(control.1 as f32, &pose).outline();
            &tilted[..]
        } else if let Some(press) = super::motion::Motion::new(control, t.depth) {
            moved = press.outline(&regions[index as usize]);
            moved.as_slice()
        } else {
            regions[index as usize].polygon.as_slice()
        };
        wire.render(&t, shape, clip)
    })
}

#[derive(Debug)]
struct Route {
    knots: [Point; 8],
    count: usize,
}

// Separate the moving end of a wire from the long stationary section.
// The two images own disjoint sets of whole pixels, even on fractional
// displays. A corner can be inside the tile or outside it.
struct Tile {
    start: Point,
    end: Point,
    live: bool,
}

impl Tile {
    fn at(t: &Trace, (id, x, y): Control, region: &Region, live: bool) -> Option<Self> {
        let (x, y) = (x as f32, y as f32);
        let r = &region.cap;
        let (x0, y0, x1, y1) = match id {
            // Inside the 112-unit patch around the stick's pivot.
            6 | 7 => (x - 52., y - 52., x + 52., y + 52.),
            // The paddle's lower edge moves outward by under five units
            // and down by under four. Keep its stationary line cached.
            15..=18 => (
                r.left - 5.,
                r.top,
                r.left + r.wide + 5.,
                r.top + r.tall + 4.,
            ),
            // The trigger pivots down into the skirt and never moves sideways.
            22..=25 => (r.left, r.top, r.left + r.wide, super::lever::SKIRT_BASE),
            _ => return None,
        };
        let halo = t.weight * 0.5 + 1.;
        Some(Self {
            start: Point::new(
                (t.origin_x + x0 * t.scale - halo).floor(),
                (t.origin_y + y0 * t.scale - halo).floor(),
            ),
            end: Point::new(
                (t.origin_x + x1 * t.scale + halo).ceil(),
                (t.origin_y + y1 * t.scale + halo).ceil(),
            ),
            live,
        })
    }

    fn clear(&self, alpha: &mut [u8], pen: &Pen, at: Point) {
        let lo = |f: f32| f.max(0.) as usize;
        let left = lo(self.start.x - at.x);
        let right = lo(self.end.x - at.x).min(pen.width as usize);
        if left < right {
            let stride = pen.width as usize;
            for y in lo(self.start.y - at.y)..lo(self.end.y - at.y).min(pen.height as usize) {
                alpha[y * stride + left..y * stride + right].fill(0);
            }
        }
    }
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

    fn render(mut self, t: &Trace, shape: &[XY], clip: Option<Tile>) -> Overlay {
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
        let mut offset = Point::new((low.x - halo).floor(), (low.y - halo).floor());
        let mut end = Point::new((high.x + halo).ceil(), (high.y + halo).ceil());
        if let Some(tile) = &clip
            && tile.live
        {
            offset.x = offset.x.max(tile.start.x);
            offset.y = offset.y.max(tile.start.y);
            end.x = end.x.min(tile.end.x);
            end.y = end.y.min(tile.end.y);
        }
        let pen = Pen {
            width: (end.x - offset.x) as i32,
            height: (end.y - offset.y) as i32,
            weight: t.weight,
            tint: t.tint,
        };
        let mut path = self.knots.map(|p| Command::LineTo(p - offset));
        path[0] = Command::MoveTo(self.knots[0] - offset);
        Overlay {
            graphic: highlight::draw(Mask::new(&path[..n]), &pen, |alpha| {
                if let Some(tile) = clip
                    && !tile.live
                {
                    tile.clear(alpha, &pen, offset);
                }
            }),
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
mod tests;

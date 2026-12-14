//! Motion of the trigger faces and rear paddles. The hinge stays on the
//! measured seam. The contact edge moves down into the grip, away from
//! the centreline of the controller. Only the photograph is transformed.
//! Input thresholds and the reported travel remain independent of the view.
use super::{
    Command, Point, REAR, Region, SHAPES, XY,
    texture::{Photo, Rgb},
};
use crate::ui::{Overlay, Pen, Position};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use zeno::{Join, Mask, Stroke};

pub(super) const SKIRT_BASE: f32 = 103.;

#[derive(Clone, Copy)]
pub(super) struct Lever {
    top: f32,
    reach: f32,
    side: f32,
    trigger: bool,
}

impl Lever {
    pub(super) fn new(id: usize, depth: f32) -> Option<Self> {
        if !depth.is_finite() || depth <= 0. {
            return None;
        }
        let depth = depth.min(1.);
        match id {
            15..=18 => {
                let (s, c) = (0.165 * depth).sin_cos();
                Some(Self {
                    top: if id <= 16 { 217. } else { 296. },
                    reach: c + 0.42 * s,
                    side: if matches!(id, 15 | 17) {
                        -0.46 * s
                    } else {
                        0.46 * s
                    },
                    trigger: false,
                })
            }
            22..=25 => {
                let (s, c) = (0.315 * depth).sin_cos();
                Some(Self {
                    top: 46.3,
                    reach: c + 1.44 * s,
                    side: 0.,
                    trigger: true,
                })
            }
            _ => None,
        }
    }

    fn hinge(self, x: f32) -> f32 {
        if !self.trigger {
            return self.top;
        }
        let d = x.min(800. - x) - 247.;
        self.top + 0.0038 * d * d
    }

    fn project(self, (x, y): XY) -> XY {
        let arm = (y - self.hinge(x)).max(0.);
        (x + self.side * arm, y + (self.reach - 1.) * arm)
    }

    pub(super) fn source(self, x: f32, y: f32) -> XY {
        let arm = (y - self.hinge(x)).max(0.) / self.reach;
        (x - self.side * arm, y - (self.reach - 1.) * arm)
    }

    pub(super) fn outline(self, r: &Region) -> Vec<XY> {
        r.polygon.iter().map(|&p| self.project(p)).collect()
    }

    // The glossy skirt below the trigger foreshortens as its upper edge
    // descends. Keep the bumper above it and the housing below it fixed.
    fn skirt(self, x: f32, y: f32) -> Option<(f32, f32)> {
        let x = x.min(800. - x);
        if !self.trigger || !(186.0..270.).contains(&x) {
            return None;
        }
        let d = (240. - x).max(0.);
        let lip = 67. + 0.0057 * d * d;
        let tip = self.project((x, lip)).1;
        let floor = 102. - 0.003 * (x - 221.) * (x - 221.);
        if !(tip..floor).contains(&y) {
            return None;
        }
        let t = (y - tip) / (floor - tip);
        let edge = (x - 186. - 6. * t).min(270. - 15. * t - x);
        Some((lip + t * (floor - lip), (edge / 6.).clamp(0., 1.)))
    }
}

// A projected tip can fall outside the resting outline. Check the moving
// surface before falling back to the stationary socket and its click margin.
pub(super) fn hit(x: f32, y: f32, left: &Position, right: &Position, paddles: i32) -> Option<i32> {
    SHAPES.with(|sides| {
        for (i, &(id, _, _)) in REAR.iter().enumerate() {
            let depth = match id {
                15..=18 if paddles & (1 << (id - 15)) != 0 => 1.,
                22 if left.active && left.dx >= 8 => left.dx as f32 * 0.01,
                23 if right.active && right.dx >= 8 => right.dx as f32 * 0.01,
                _ => continue,
            };
            let (u, v) = Lever::new(id, depth)?.source(x, y);
            if sides[0][i].distance(u, v) <= 0. {
                return Some(i as i32);
            }
        }
        None
    })
}

pub(super) fn render(index: i32, depth: f32, image: Image, pen: Pen) -> Overlay {
    let Some(&(id, _, _)) = REAR.get(index as usize) else {
        return Overlay::default();
    };
    let Some(lever) = Lever::new(id, depth) else {
        return Overlay::default();
    };
    if !(64..=8192).contains(&pen.width) || pen.height <= 0 || !(0.1..=32.).contains(&pen.weight) {
        return Overlay::default();
    }
    let Some(buffer) = image.to_rgba8_premultiplied() else {
        return Overlay::default();
    };
    let Some(photo) = Photo::new(&buffer) else {
        return Overlay::default();
    };
    SHAPES.with(|sides| lever.draw(&sides[0][index as usize], &photo, &pen))
}

impl Lever {
    fn draw(self, region: &Region, photo: &Photo<'_>, pen: &Pen) -> Overlay {
        let scale = pen.width as f32 / 800.;
        let cap = &region.cap;
        let corner = Point::new(cap.left, cap.top) * scale;
        let margin = scale * 6. + 0.5 * pen.weight + 1.;
        let offset = Point::new((corner.x - margin).floor(), (corner.y - margin).floor());
        let bottom = if self.trigger {
            SKIRT_BASE
        } else {
            cap.top + cap.tall
        };
        let width = ((cap.left + cap.wide) * scale + margin - offset.x).ceil() as u32;
        let height = (bottom * scale + margin - offset.y).ceil() as u32;
        let count = (width * height) as usize;
        let mut masks = vec![0u8; 3 * count];
        let (faces, rim) = masks.split_at_mut(2 * count);

        // Two coverage maps isolate the strip uncovered at the trailing
        // edge and the strip newly covered at the tip. The third is only
        // the anti-aliased outline. No tint is applied inside the face.
        let mut path = Vec::with_capacity(region.polygon.len() + 1);
        for (stage, alpha) in faces.chunks_exact_mut(count).enumerate() {
            path.clear();
            for (i, &p) in region.polygon.iter().enumerate() {
                let (x, y) = if stage == 0 { p } else { self.project(p) };
                let at = Point::new(x, y) * scale - offset;
                path.push(if i == 0 {
                    Command::MoveTo(at)
                } else {
                    Command::LineTo(at)
                });
            }
            path.push(Command::Close);
            Mask::new(path.as_slice())
                .size(width, height)
                .render_into(alpha, None);
        }
        Mask::new(path.as_slice())
            .size(width, height)
            .style(Stroke::new(pen.weight).scale(false).join(Join::Round))
            .render_into(rim, None);
        let (old, new) = faces.split_at(count);
        let tint = Rgb(
            pen.tint.red() as f32,
            pen.tint.green() as f32,
            pen.tint.blue() as f32,
        );
        let mut patch = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
        let step = scale.recip();
        for (iy, row) in patch
            .make_mut_slice()
            .chunks_exact_mut(width as usize)
            .enumerate()
        {
            let y = (offset.y + iy as f32 + 0.5) * step;
            for (ix, dest) in row.iter_mut().enumerate() {
                let i = iy * width as usize + ix;
                let (a, b, edge) = (old[i], new[i], rim[i]);
                // Leave the undisturbed paddle and its lettering transparent
                // so the original pixels pass through without resampling.
                if !self.trigger && a == b && edge == 0 {
                    continue;
                }
                if edge == 255 {
                    *dest = tint.pixel();
                    continue;
                }
                let x = (offset.x + ix as f32 + 0.5) * step;
                // Opaque parts of the projected face hide the original
                // surface. Only the antialiased fringe needs both samples.
                let coverage = if self.trigger { b } else { b.saturating_sub(a) };
                if coverage == 255 {
                    let (u, v) = self.source(x, y);
                    *dest = photo.sample(u, v).mix(tint, edge as f32 / 255.).pixel();
                    continue;
                }
                let skirt = self.skirt(x, y);
                if a == 0 && b == 0 && edge == 0 && skirt.is_none() {
                    continue;
                }
                if let Some((source, 1.)) = skirt
                    && coverage == 0
                    && edge == 0
                {
                    *dest = photo.sample(x, source).pixel();
                    continue;
                }
                let mut base = photo.sample(x, y);
                if let Some((source, weight)) = skirt {
                    base = base.mix(photo.sample(x, source), weight);
                } else if a > b {
                    base = base.mix(Rgb(5., 5., 6.), (a - b) as f32 * (0.8 / 255.));
                }
                if coverage != 0 {
                    let (u, v) = self.source(x, y);
                    base = base.mix(photo.sample(u, v), coverage as f32 / 255.);
                }
                *dest = base.mix(tint, edge as f32 / 255.).pixel();
            }
        }
        Overlay {
            graphic: Image::from_rgba8_premultiplied(patch),
            left: offset.x - corner.x,
            top: offset.y - corner.y,
        }
    }
}

#[cfg(test)]
mod tests;

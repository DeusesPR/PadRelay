//! Share the press transform between the visible surface and the line
//! endpoint. Geometry is relative to the 800 × 450 reference photo.
use super::{
    Command, Control, FRONT, Point, REAR, Region, SHAPES, XY,
    highlight::arm_alpha,
    lever::{Lever, SKIRT_BASE},
    texture::{Photo, Rgb},
};
use crate::ui::{Overlay, Pen};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use zeno::{Join, Mask, Stroke};

#[derive(Clone, Copy)]
pub(super) enum Motion {
    Lever(Lever),
    Button { center: XY, scale: f32, travel: f32 },
}

impl Motion {
    pub(super) fn new((id, x, y): Control, depth: f32) -> Option<Self> {
        if !depth.is_finite() || depth <= 0. {
            return None;
        }
        // The shoulders and pads travel less relative to their width
        // than a face button. These are the original map's dimensions.
        let (shrink, travel) = match id {
            4 | 5 => (0.024, 1.8),
            20 | 21 => (0.026, 1.3),
            0..=3 | 8..=14 | 19 => (0.075, 1.4),
            _ => return Lever::new(id, depth).map(Self::Lever),
        };
        let depth = depth.min(1.);
        Some(Self::Button {
            center: (x as f32, y as f32),
            scale: 1. - shrink * depth,
            travel: travel * depth,
        })
    }

    fn project(self, (x, y): XY) -> XY {
        match self {
            Self::Lever(l) => l.project((x, y)),
            Self::Button {
                center: (u, v),
                scale,
                travel,
            } => (u + (x - u) * scale, v + (y - v) * scale + travel),
        }
    }

    fn source(self, x: f32, y: f32) -> XY {
        match self {
            Self::Lever(l) => l.source(x, y),
            Self::Button {
                center: (u, v),
                scale,
                travel,
            } => (u + (x - u) / scale, v + (y - v - travel) / scale),
        }
    }

    pub(super) fn outline(self, region: &Region) -> Vec<XY> {
        region.polygon.iter().map(|&p| self.project(p)).collect()
    }
}

pub(super) fn render(front: bool, index: i32, depth: f32, image: Image, pen: Pen) -> Overlay {
    let controls = if front {
        FRONT.as_slice()
    } else {
        REAR.as_slice()
    };
    let Some(&control) = controls.get(index as usize) else {
        return Overlay::default();
    };
    let Some(motion) = Motion::new(control, depth) else {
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
    SHAPES.with(|sides| motion.draw(&sides[front as usize][index as usize], &photo, &pen))
}

impl Motion {
    fn draw(self, region: &Region, photo: &Photo<'_>, pen: &Pen) -> Overlay {
        let scale = pen.width as f32 / 800.;
        let cap = &region.cap;
        let corner = Point::new(cap.left, cap.top) * scale;
        let margin = scale * 6. + 0.5 * pen.weight + 1.;
        let offset = Point::new((corner.x - margin).floor(), (corner.y - margin).floor());
        let skirt = match self {
            Self::Lever(l) if l.trigger => Some(l),
            _ => None,
        };
        let fixed_stamp = matches!(self, Self::Lever(l) if !l.trigger);
        let bottom = if skirt.is_some() {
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
        // A released paddle can still be on its way back. Only keep the
        // outline if the player is still hovering or editing that control.
        if pen.tint.alpha() != 0 {
            Mask::new(path.as_slice())
                .size(width, height)
                .style(Stroke::new(pen.weight).scale(false).join(Join::Round))
                .render_into(rim, None);
        }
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
                let (a, b, mut edge) = (old[i], new[i], rim[i]);
                // Leave the undisturbed paddle and its lettering transparent
                // so the original pixels pass through without resampling.
                if skirt.is_none() && edge == 0 && (a == b && (fixed_stamp || a == 0)) {
                    continue;
                }
                let x = (offset.x + ix as f32 + 0.5) * step;
                if region.rocker {
                    // Keep the shared centre of the D-pad stationary.
                    if arm_alpha(x, y, 255) == 0 {
                        continue;
                    }
                    edge = arm_alpha(x, y, edge);
                }
                if edge == 255 {
                    *dest = tint.pixel();
                    continue;
                }
                // Opaque parts of the projected face hide the original
                // surface. Only the antialiased fringe needs both samples.
                let coverage = if fixed_stamp { b.saturating_sub(a) } else { b };
                if coverage == 255 {
                    let (u, v) = self.source(x, y);
                    *dest = photo.sample(u, v).mix(tint, edge as f32 / 255.).pixel();
                    continue;
                }
                let skirt = skirt.and_then(|l| l.skirt(x, y));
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
                } else if !region.rocker && a > b {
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
mod tests {
    use super::*;

    #[test]
    fn buttons_sink_along_their_own_axis_and_lines_stop_at_the_new_edge() {
        let mut tested = 0;
        for (front, controls) in [(true, FRONT.as_slice()), (false, REAR.as_slice())] {
            for &control in controls {
                let (id, x, y) = control;
                if !matches!(id, 0..=5 | 8..=14 | 19..=21) {
                    continue;
                }
                tested += 1;
                let region = Region::new(control, front);
                let press = Motion::new(control, 1.).unwrap();
                let center = (x as f32, y as f32);
                let moved = press.project(center);
                assert_eq!(center.0, moved.0);
                let travel = match id {
                    4 | 5 => 1.8,
                    20 | 21 => 1.3,
                    _ => 1.4,
                };
                assert!((moved.1 - center.1 - travel).abs() < 0.001);
                let rim = press.outline(&region);
                for (&(x, y), &(u, v)) in rim.iter().zip(&region.polygon) {
                    let (a, b) = press.source(x, y);
                    assert!((a - u).hypot(b - v) < 0.001);
                }
                let goal = Point::new(center.0, center.1);
                for angle in (0..360).step_by(10) {
                    let (dy, dx) = (angle as f32).to_radians().sin_cos();
                    let ray = Point::new(dx, dy);
                    let mut path = [goal + ray * 128., goal];
                    assert_eq!(Region::trim(&rim, &mut path, Point::ZERO, 1.), Some(2));
                    let distance = |p: Point| {
                        let (u, v) = press.source(p.x, p.y);
                        region.distance(u, v)
                    };
                    assert!(distance(path[1]).abs().sqrt() < 0.01, "{id} at {angle}");
                    assert!(distance(path[1] + ray * 0.1) > 0., "{id} at {angle}");
                }
            }
        }
        assert_eq!(tested, 18);
        for id in [6, 7, 26, 27, 28, 29, 30, 31] {
            assert!(Motion::new((id, 400, 200), 1.).is_none());
        }
        for d in [0., -1., f32::NAN, f32::INFINITY] {
            assert!(Motion::new((0, 400, 200), d).is_none());
        }
    }
}

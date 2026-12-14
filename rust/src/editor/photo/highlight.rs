//! Keep each contour in a tightly bounded image. Slint can reuse the
//! stationary outlines while the live grip or touch position changes.
//! Both use the same boundary as pointer picking in the original photo.
use super::{Command, FRONT, Point, Region, SHAPES, XY, stick};
use crate::ui::{App, Highlight, Pen, Trace};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use zeno::{Join, Mask, Stroke, Transform};

pub(crate) fn bind_highlights(app: &App) {
    let drawing = app.global::<Highlight>();
    drawing.on_outline(|front, index, pen| {
        SHAPES.with(|sides| {
            sides[front as usize]
                .get(index as usize)
                .map(|region| region.outline(&pen))
                .unwrap_or_default()
        })
    });
    drawing.on_stick(stick::render);
    drawing.on_connector(|front, index, trace, pen, pose| {
        if front
            && pose.active
            && let Some(&(6 | 7, x, _)) = FRONT.get(index as usize)
        {
            let rim = stick::Stick::project(x as f32, &pose).outline();
            return Region::connector(&rim, trace, &pen);
        }
        SHAPES.with(|sides| {
            sides[front as usize]
                .get(index as usize)
                .map(|region| Region::connector(&region.polygon, trace, &pen))
                .unwrap_or_default()
        })
    });
}

impl Region {
    fn outline(&self, pen: &Pen) -> Image {
        let scale = Transform::scale(
            (pen.width as f32 - pen.weight) / self.cap.wide,
            (pen.height as f32 - pen.weight) / self.cap.tall,
        );
        let half = pen.weight / 2.;
        let mut mask = Mask::new(self.path.as_slice());
        mask.transform(Some(scale)).render_offset((half, half));
        draw(mask, pen)
    }

    fn connector(polygon: &[XY], t: Trace, pen: &Pen) -> Image {
        let mut route = [
            Point::new(t.start_x, t.start_y),
            Point::new(t.lane, t.start_y + t.turn),
            Point::new(t.corner, t.elbow),
            Point::new(t.bend_x, t.bend_y),
            Point::new(t.end_x, t.end_y),
        ];
        let origin = Point::new(t.origin_x, t.origin_y);
        let Some(len) = Self::trim(polygon, &mut route, origin, t.scale) else {
            return Image::default();
        };
        let mut path = route.map(Command::LineTo);
        path[0] = Command::MoveTo(route[0]);
        draw(Mask::new(&path[..len]), pen)
    }

    // A wire can arrive from any side, and even meet a thin shoulder before
    // the last bend. Stop at the first crossing, in photo coordinates. A
    // radius or bounding box would leave a gap on diagonal approaches.
    fn trim(polygon: &[XY], route: &mut [Point], origin: Point, scale: f32) -> Option<usize> {
        if !scale.is_finite() || scale <= 0. {
            return None;
        }
        let to_photo = |p| (p - origin) * scale.recip();
        for i in 1..route.len() {
            let start = to_photo(route[i - 1]);
            let delta = to_photo(route[i]) - start;
            if delta == Point::ZERO {
                continue;
            }
            let mut first = f32::INFINITY;
            let &(x, y) = polygon.last()?;
            let mut a = Point::new(x, y);
            for &(x, y) in polygon {
                let b = Point::new(x, y);
                let edge = b - a;
                let gap = a - start;
                a = b;
                let denom = delta.cross(edge);
                if denom.abs() <= f32::EPSILON {
                    continue;
                }
                let along = gap.cross(edge) / denom;
                let across = gap.cross(delta) / denom;
                if (0.0..=1.0).contains(&along) && (0.0..=1.0).contains(&across) {
                    first = first.min(along);
                }
            }
            if first.is_finite() {
                route[i] = route[i - 1] + (route[i] - route[i - 1]) * first;
                return Some(i + 1);
            }
        }
        None
    }
}

fn draw(mut mask: Mask<'_, '_, &[Command]>, pen: &Pen) -> Image {
    let (w, h) = (pen.width as u32, pen.height as u32);
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > 4 * 1024 * 1024 {
        return Image::default();
    }
    let mut alpha = vec![0u8; (w * h) as usize];
    let mut image = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    mask.size(w, h);
    let mut stroke = Stroke::new(pen.weight);
    stroke.scale(false).join(Join::Round);
    mask.style(stroke).render_into(&mut alpha, None);
    for (px, coverage) in image.make_mut_slice().iter_mut().zip(alpha) {
        let put = |channel| scaled(channel, coverage.into());
        *px = Rgba8Pixel {
            r: put(pen.tint.red()),
            g: put(pen.tint.green()),
            b: put(pen.tint.blue()),
            a: coverage,
        };
    }
    Image::from_rgba8_premultiplied(image)
}

fn scaled(value: u8, alpha: u16) -> u8 {
    ((value as u16 * alpha + 127) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Color;

    #[test]
    fn every_visible_outline_has_an_edge_and_premultiplied_transparency() {
        SHAPES.with(|sides| {
            for region in sides.iter().flatten() {
                for scale in [0.35f32, 1., 1.5, 2.] {
                    let weight = (1.75 * scale).max(1.5);
                    let pen = Pen {
                        width: (region.cap.wide * scale + weight).round() as i32,
                        height: (region.cap.tall * scale + weight).round() as i32,
                        tint: Color::from_rgb_u8(255, 119, 103),
                        weight,
                    };
                    let raster = region.outline(&pen).to_rgba8_premultiplied().unwrap();
                    let pixels = raster.as_slice();
                    assert!(
                        pixels
                            .iter()
                            .all(|px| px.r == px.a && px.g <= px.a && px.b <= px.a)
                    );
                    assert!(pixels.iter().any(|px| px.a >= 200));
                    assert!(pixels.iter().any(|px| px.a > 0 && px.a < 200));
                }
            }
        });
    }
    #[test]
    fn outlines_leave_the_original_button_visible() {
        for (front, controls) in [
            (true, FRONT.as_slice()),
            (false, super::super::REAR.as_slice()),
        ] {
            for &(id, x, y) in controls {
                let region = Region::new((id, x, y), front);
                let cap = &region.cap;
                let pen = Pen {
                    width: (cap.wide * 2. + 3.).round() as i32,
                    height: (cap.tall * 2. + 3.).round() as i32,
                    weight: 3.,
                    ..Default::default()
                };
                let image = region.outline(&pen).to_rgba8_premultiplied().unwrap();
                let offset =
                    |center: i32, start: f32| (2. * (center as f32 - start) + 1.5) as usize;
                let pixel = offset(y, cap.top) * pen.width as usize + offset(x, cap.left);
                assert_eq!(image.as_slice()[pixel].a, 0, "control {id} has a fill");
            }
        }
    }

    #[test]
    fn callouts_meet_the_outline_from_every_side() {
        for (front, controls) in [
            (true, FRONT.as_slice()),
            (false, super::super::REAR.as_slice()),
        ] {
            for &(id, x, y) in controls {
                let mut region = Region::new((id, x, y), front);
                region.pickable = true; // include the alternative trigger stages
                let target = Point::new(x as f32, y as f32);
                for scale in [0.35, 1., 1.25, 1.5, 2., 4.] {
                    let origin = Point::new(-200.2, -72.3);
                    let center = origin + target * scale;
                    for angle in (0..360).step_by(15) {
                        let (dy, dx) = (angle as f32).to_radians().sin_cos();
                        let direction = Point::new(dx, dy);
                        let start = center + direction * (150. * scale);
                        // Include repeated points and an elbow inside the button.
                        let mut route = [start, start, center, center];
                        let len = Region::trim(&region.polygon, &mut route, origin, scale)
                            .unwrap_or_else(|| {
                                panic!("missed {id} at {angle} degrees, scale {scale}")
                            });
                        assert_eq!(len, 3);
                        let hit = (route[len - 1] - origin) * scale.recip();
                        let before = hit + direction * 0.02;
                        assert!(
                            region.distance(hit.x, hit.y).abs() < 0.001f32.powi(2),
                            "control {id} off rim"
                        );
                        assert!(
                            region.distance(before.x, before.y) >= 0.,
                            "control {id} crossed rim"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn moving_stick_lines_touch_the_projected_edge_at_every_angle() {
        for &(id, x, y) in &FRONT {
            if !matches!(id, 6 | 7) {
                continue;
            }
            let start = Point::new(if id == 6 { 212. } else { 588. }, 195.);
            for angle in (0..360).step_by(3) {
                let (dy, dx) = (angle as f32).to_radians().sin_cos();
                let pos = crate::ui::Position {
                    dx: (100. * dx).round() as i32,
                    dy: (100. * dy).round() as i32,
                    active: true,
                };
                let stick = stick::Stick::project(x as f32, &pos);
                let mut points = [start, Point::new(x as f32, y as f32)];
                assert_eq!(
                    Region::trim(&stick.outline(), &mut points, Point::ZERO, 1.),
                    Some(2)
                );
                // The 64-sided polygon deviates by at most 0.04 design units.
                assert!(stick.rim(points[1]).abs() < 0.04);
            }
        }
    }

    #[test]
    fn invalid_geometry_does_not_allocate_an_unbounded_texture() {
        let pen = Pen {
            width: 8192,
            height: 8192,
            ..Default::default()
        };
        assert_eq!(
            draw(Mask::new([Command::Close].as_slice()), &pen)
                .size()
                .width,
            0
        );
        let pen = Pen {
            width: -1,
            height: 16,
            ..Default::default()
        };
        assert_eq!(
            draw(Mask::new([Command::Close].as_slice()), &pen)
                .size()
                .height,
            0
        );
    }
}

//! Keep each contour in a tightly bounded image. Slint can reuse the
//! stationary outlines while the live grip or touch position changes.
//! Both use the same boundary as pointer picking in the original photo.
use super::{Command, Point, Region, SHAPES, XY, motion, stick, wire};
use crate::ui::{App, Cap, Highlight, Pen};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use zeno::{Join, Mask, Stroke, Transform};

pub(crate) fn bind_highlights(app: &App) {
    let drawing = app.global::<Highlight>();
    drawing.set_spotlight(spotlight());
    drawing.on_outline(|front, index, pen| {
        SHAPES.with(|sides| {
            sides[front as usize]
                .get(index as usize)
                .map(|region| region.outline(&pen))
                .unwrap_or_default()
        })
    });
    drawing.on_stick(stick::render);
    drawing.on_press(motion::render);
    drawing.on_connector(|front, i, path| wire::render(front, i, path, None));
    drawing.on_live_tip(|front, i, mut path, pos, depth| {
        path.depth = depth;
        wire::render(front, i, path, Some(pos))
    });
}

// The software renderer otherwise recomputes the gradient underneath every
// hover and stick sample. Share one small, opaque texture across both views.
// A sub-level dither keeps the 17-step falloff smooth on wide displays.
fn spotlight() -> Image {
    use slint::Rgb8Pixel;
    const SIDE: usize = 384;
    let mut image = SharedPixelBuffer::<Rgb8Pixel>::new(SIDE as u32, SIDE as u32);
    let mut state = 0x5bd1_e995u32;
    let (rows, _) = image.make_mut_slice().as_chunks_mut::<SIDE>();
    for (row, line) in rows.iter_mut().enumerate() {
        let y = (2 * row + 1) as f32 / SIDE as f32 - 1.;
        for (col, pixel) in line.iter_mut().enumerate() {
            let x = (2 * col + 1) as f32 / SIDE as f32 - 1.;
            let a = (1. - (x * x + y * y).sqrt()).max(0.);
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let dither = (state >> 24) as f32 / 256.;
            *pixel = Rgb8Pixel {
                r: 16 + (17. * a + dither) as u8,
                g: 17 + (19. * a + dither) as u8,
                b: 22 + (22. * a + dither) as u8,
            };
        }
    }
    Image::from_rgb8(image)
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
        draw(mask, pen, |coverage| {
            if self.rocker {
                fade_hub(coverage, &self.cap, pen);
            }
        })
    }

    // A wire can arrive from any side, and even meet a thin shoulder before
    // the last bend. Stop at the first crossing, in photo coordinates. A
    // radius or bounding box would leave a gap on diagonal approaches.
    pub(super) fn trim(
        polygon: &[XY],
        route: &mut [Point],
        origin: Point,
        scale: f32,
    ) -> Option<usize> {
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
            let mut side = (a - start).cross(delta);
            for &(x, y) in polygon {
                let b = Point::new(x, y);
                // Share one signed distance at each vertex. Testing both
                // edges separately can round a corner out of *both* edges.
                let next = (b - start).cross(delta);
                if (side <= 0. && next >= 0. || side >= 0. && next <= 0.) && side != next {
                    let hit = a + (b - a) * (side / (side - next));
                    let along = (hit - start).dot(delta) / delta.dot(delta);
                    if (0.0..=1.0).contains(&along) {
                        first = first.min(along);
                    }
                }
                a = b;
                side = next;
            }
            if first.is_finite() {
                route[i] = route[i - 1] + (route[i] - route[i - 1]) * first;
                return Some(i + 1);
            }
        }
        None
    }
}

pub(super) fn draw(
    mut mask: Mask<'_, '_, &[Command]>,
    pen: &Pen,
    finish: impl FnOnce(&mut [u8]),
) -> Image {
    let (w, h) = (pen.width as u32, pen.height as u32);
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > 4 * 1024 * 1024 {
        return Image::default();
    }
    let mut image = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let pixels = image.make_mut_bytes();
    mask.size(w, h);
    let mut stroke = Stroke::new(pen.weight);
    stroke.scale(false).join(Join::Round);
    mask.style(stroke)
        .render_into(&mut pixels[..(w * h) as usize], None);
    finish(&mut pixels[..(w * h) as usize]);
    tint_in_place(pixels, pen.tint);
    Image::from_rgba8_premultiplied(image)
}

pub(super) fn arm_alpha(x: f32, y: f32, alpha: u8) -> u8 {
    let distance = (x - 233.5).abs().max((y - 112.7).abs());
    if distance < 15. {
        0
    } else if distance < 23. {
        (alpha as f32 * ((distance - 14.) / 9.)).round() as u8
    } else {
        alpha
    }
}

// Each direction is one arm of the same rocker. The full polygon still
// owns its click area, but its rim fades before the shared centre.
fn fade_hub(coverage: &mut [u8], cap: &Cap, pen: &Pen) {
    let sx = cap.wide / (pen.width as f32 - pen.weight).max(1.);
    let sy = cap.tall / (pen.height as f32 - pen.weight).max(1.);
    let inset = (1. - pen.weight) * 0.5;
    for (j, row) in coverage.chunks_exact_mut(pen.width as usize).enumerate() {
        let y = cap.top + (j as f32 + inset) * sy;
        if (y - 112.7).abs() >= 23. {
            continue;
        }
        for (i, alpha) in row.iter_mut().enumerate() {
            if *alpha != 0 {
                let x = cap.left + (i as f32 + inset) * sx;
                *alpha = arm_alpha(x, y, *alpha);
            }
        }
    }
}

// Zeno writes one byte per pixel into the start of the blank RGBA image.
// Expand backwards so the four-byte writes never overwrite unread samples.
// A long diagonal leaves most of its rectangle completely transparent.
fn tint_in_place(pixels: &mut [u8], tint: slint::Color) {
    let color = |alpha: u8| {
        let put = |value: u8| ((value as u16 * alpha as u16 + 127) / 255) as u8;
        [put(tint.red()), put(tint.green()), put(tint.blue()), alpha]
    };
    let mut end = pixels.len() / 4;
    while let Some(&block) = pixels[..end].last_chunk::<16>() {
        let start = end - block.len();
        if block != [0; 16] {
            pixels[start..end].fill(0);
            let (rgba, _) = pixels[4 * start..4 * end].as_chunks_mut::<4>();
            for (dst, alpha) in rgba.iter_mut().zip(block) {
                if alpha != 0 {
                    *dst = color(alpha);
                }
            }
        }
        end = start;
    }
    for i in (0..end).rev() {
        let alpha = std::mem::take(&mut pixels[i]);
        pixels[4 * i..][..4].copy_from_slice(&color(alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::super::FRONT;
    use super::*;
    use slint::Color;

    #[test]
    fn shared_spotlight_matches_the_dark_surface_and_soft_center() {
        let light = spotlight().to_rgb8().unwrap();
        let side = light.width() as usize;
        assert_eq!(side, light.height() as usize);
        assert!(light.as_bytes().len() < 512 * 1024);
        for (i, pixel) in light.as_slice().iter().enumerate() {
            let dx = ((i % side) as f64 + 0.5) * 2. / side as f64 - 1.;
            let dy = ((i / side) as f64 + 0.5) * 2. / side as f64 - 1.;
            let strength = (1. - dx.hypot(dy)).max(0.);
            for (channel, start, end) in [
                (pixel.r, 16., 33.),
                (pixel.g, 17., 36.),
                (pixel.b, 22., 44.),
            ] {
                assert!((channel as f64 - (start + (end - start) * strength)).abs() <= 1.);
            }
        }
    }

    #[test]
    fn sparse_strokes_expand_exactly_for_odd_sizes_and_empty_blocks() {
        for len in 0..=257 {
            let mut image = vec![0u8; len * 4];
            let mut expected = Vec::new();
            for (i, alpha) in image[..len].iter_mut().enumerate() {
                *alpha = if (i / 32) % 2 == 1 {
                    0
                } else {
                    (i * 197 + len) as u8
                };
                for c in [104, 231, 188, 255] {
                    expected.push(((c * u32::from(*alpha) + 127) / 255) as u8);
                }
            }
            tint_in_place(&mut image, Color::from_rgb_u8(104, 231, 188));
            assert_eq!(image, expected, "{len} pixels");
        }
    }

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
    fn dpad_keeps_the_hub_open_and_the_outer_edges_lit() {
        for &control in FRONT.iter().filter(|p| matches!(p.0, 11..=14)) {
            let region = Region::new(control, true);
            for scale in [0.35, 0.7, 1., 1.25, 1.5, 2., 4.] {
                let c = &region.cap;
                let pen = Pen {
                    width: (c.wide * scale + 2.).round() as i32,
                    height: (c.tall * scale + 2.).round() as i32,
                    weight: 2.,
                    tint: Color::from_rgb_u8(255, 119, 103),
                };
                let image = region.outline(&pen).to_rgba8_premultiplied().unwrap();
                let mut visible = 0;
                for (i, px) in image.as_slice().iter().enumerate() {
                    let u = (i % pen.width as usize) as f32 - 0.5;
                    let v = (i / pen.width as usize) as f32 - 0.5;
                    let x = c.left + u * c.wide / (pen.width - 2) as f32;
                    let y = c.top + v * c.tall / (pen.height - 2) as f32;
                    let d = (x - 233.5).abs().max((y - 112.7).abs());
                    if d < 14.99 {
                        assert_eq!(px.a, 0, "the hub was boxed in for {}", control.0);
                    } else if d >= 23. && px.a >= 200 {
                        visible += 1;
                    }
                }
                assert!(visible > 5);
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
                    clicked: false,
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
            draw(Mask::new([Command::Close].as_slice()), &pen, |_| {})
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
            draw(Mask::new([Command::Close].as_slice()), &pen, |_| {})
                .size()
                .height,
            0
        );
    }
}

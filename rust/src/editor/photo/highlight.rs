//! Keep each contour in a tightly bounded image. Partially overlapping dirty
//! rectangles can blend one translucent vector path several times. With an
//! image Slint composites each pixel just once, and a stick movement needn't
//! rasterize the stationary outline and its connector again.
use super::{Command, Point, Region, SHAPES};
use crate::ui::{App, Highlight, Pen, Trace};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use zeno::{Join, Mask, Stroke, Transform};

pub(crate) fn bind_highlights(app: &App) {
    let drawing = app.global::<Highlight>();
    drawing.on_outline(|front, index, pen, lit| {
        SHAPES.with(|sides| {
            sides[front as usize]
                .get(index as usize)
                .map(|region| region.outline(&pen, lit))
                .unwrap_or_default()
        })
    });
    drawing.on_connector(|trace, pen| connector(trace, &pen));
}

impl Region {
    fn outline(&self, pen: &Pen, lit: bool) -> Image {
        let scale = Transform::scale(
            (pen.width as f32 - pen.weight) / self.cap.wide,
            (pen.height as f32 - pen.weight) / self.cap.tall,
        );
        let half = pen.weight / 2.;
        let mut mask = Mask::new(self.path.as_slice());
        mask.transform(Some(scale)).render_offset((half, half));
        let fill = if lit { 34 } else { 26 };
        draw(mask, pen, fill)
    }
}

fn connector(t: Trace, pen: &Pen) -> Image {
    let path = [
        Command::MoveTo(Point::new(t.start_x, t.start_y)),
        Command::LineTo(Point::new(t.lane, t.start_y + t.turn)),
        Command::LineTo(Point::new(t.corner, t.elbow)),
        Command::LineTo(Point::new(t.bend_x, t.bend_y)),
        Command::LineTo(Point::new(t.end_x, t.end_y)),
    ];
    draw(Mask::new(path.as_slice()), pen, 0)
}

fn draw(mut mask: Mask<'_, '_, &[Command]>, pen: &Pen, fill: u16) -> Image {
    let (w, h) = (pen.width as u32, pen.height as u32);
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > 4 * 1024 * 1024 {
        return Image::default();
    }
    let mut alpha = vec![0u8; (w * h) as usize];
    let mut image = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    mask.size(w, h);
    if fill > 0 {
        mask.render_into(&mut alpha, None);
        for (px, a) in image.make_mut_slice().iter_mut().zip(&alpha) {
            px.a = scaled(*a, fill);
        }
        alpha.fill(0);
    }
    let mut stroke = Stroke::new(pen.weight);
    stroke.scale(false).join(Join::Round);
    mask.style(stroke).render_into(&mut alpha, None);
    for (px, a) in image.make_mut_slice().iter_mut().zip(alpha) {
        let coverage = a + scaled(px.a, 255 - u16::from(a));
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
                    let raster = region
                        .outline(&pen, false)
                        .to_rgba8_premultiplied()
                        .unwrap();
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
    fn invalid_geometry_does_not_allocate_an_unbounded_texture() {
        let pen = Pen {
            width: 8192,
            height: 8192,
            ..Default::default()
        };
        assert_eq!(connector(Default::default(), &pen).size().width, 0);
        let pen = Pen {
            width: -1,
            height: 16,
            ..Default::default()
        };
        assert_eq!(connector(Default::default(), &pen).size().height, 0);
    }
}

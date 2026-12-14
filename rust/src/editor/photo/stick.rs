//! Project the photographed thumb rest about its pivot. Dimensions and
//! lighting follow standalone/photo_stick_windows.go, in 800 x 450 units.
//! Only the small square around a displaced stick needs new pixels.
use super::{FRONT, Point, XY};
use crate::ui::{Pen, Position};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::sync::LazyLock;

const PITCH: f32 = 0.403;
const TRAVEL: f32 = 0.35;
const LENGTH: f32 = 58.;
const FACE: f32 = 24.6;
const RUBBER: f32 = 6.;
const RADIUS: f32 = FACE + RUBBER;
const REST_Y: f32 = 138.55;
const STEPS: usize = 64;

static CIRCLE: LazyLock<[Point; STEPS]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let (sin, cos) = (std::f32::consts::TAU * i as f32 / STEPS as f32).sin_cos();
        Point::new(cos, sin)
    })
});

pub(super) struct Stick {
    socket: f32,
    face: Point,
    normal: Point,
    facing: f32,
    shaft: f32,
    axis: Point,
    roll: Point,
    minor: f32,
    // Inverse of the two projected tangent vectors of the metal face.
    u: Point,
    v: Point,
    shine: Point,
    light: f32,
}

impl Stick {
    pub(super) fn project(x: f32, position: &Position) -> Self {
        let socket = x + 0.3f32.copysign(x - 400.);
        let movement = Point::new(position.dx as f32, position.dy as f32) * 0.01;
        let direction = movement.normalize();
        let (x, y) = (direction.x, direction.y);
        let (s, c) = (TRAVEL * movement.length().min(1.)).sin_cos();
        let (pitch, front) = PITCH.sin_cos();
        // Rotate about the axis normal to the throw. This keeps a diagonal
        // on the same circular gate as a horizontal or vertical movement.
        let normal = Point::new(s * x, front * s * y - pitch * c);
        let facing = pitch * s * y + front * c;
        let face = Point::new(socket, REST_Y + LENGTH * pitch) + normal * LENGTH;
        let roll = face - normal * RUBBER;
        let minor = FACE * facing + RUBBER;
        let twist = (c - 1.) * x * y;
        let u = Point::new(front * (1. + (c - 1.) * y * y) + pitch * s * y, -twist);
        let v = Point::new(-front * twist - pitch * s * x, 1. + (c - 1.) * x * x);
        let (sin, cos) = (normal.x * 0.82).sin_cos();
        Self {
            socket,
            face,
            normal,
            facing,
            shaft: 35. * normal.length(),
            roll,
            minor,
            axis: normal.normalize(),
            u: u * facing.recip(),
            v: v * facing.recip(),
            shine: Point::new(cos, sin),
            light: 1. - 0.26 * normal.x - 0.35 * (normal.y + pitch),
        }
    }

    pub(super) fn outline(&self) -> [XY; STEPS] {
        let adjustment = self.axis * (self.minor - RADIUS);
        CIRCLE.map(|p| {
            let pt = self.roll + p * RADIUS + adjustment * self.axis.dot(p);
            (pt.x, pt.y)
        })
    }

    // Positive inside the grip. Project the round rubber roll separately
    // from the metal face so it still has thickness at full throw.
    pub(super) fn rim(&self, at: Point) -> f32 {
        let p = at - self.roll;
        let along = self.axis.dot(p) * (RADIUS / self.minor);
        let across = self.axis.cross(p);
        RADIUS - (along * along + across * across).sqrt()
    }

    fn texture(&self, photo: &Photo, at: Point, edge: f32) -> Rgb {
        let p = at - self.face;
        let mut uv = Point::new(self.u.dot(p), self.v.dot(p));
        let radius = uv.length();
        let mut light = self.light;
        if radius > FACE {
            // Continue the original rubber texture around the near sidewall.
            let f = (radius - FACE) / (radius - FACE + edge.max(0.)).max(0.01);
            uv = uv * ((FACE + 5.5 * f) / radius);
            uv.y += 2.6 * f;
            light = 1. + 0.52 * (self.normal.dot(uv) + 0.392 * uv.y) / 30.;
        } else if radius < 21.5 {
            uv = Point::new(
                self.shine.x * uv.x - self.shine.y * uv.y,
                self.shine.y * uv.x + self.shine.x * uv.y,
            );
        }
        let color = photo.sample(self.socket + uv.x, REST_Y + 0.92 * uv.y);
        if light <= 1. {
            color.scale(light)
        } else {
            color.mix(Rgb(203., 198., 195.), (light - 1.) * 0.35)
        }
    }

    fn recess(&self, photo: &Photo, at: Point, edge: f32) -> Option<Rgb> {
        let dx = at.x - self.socket;
        let dy = (at.y - 149.) / 0.918;
        let r2 = dx * dx + dy * dy;
        let shade = if r2 < 30.9 * 30.9 {
            // Dust cover and the small section of stem exposed at full throw.
            let z = (1. - r2 / 1024.).sqrt();
            let highlight = (0.88 * z - 0.30 * dx / 32. - 0.37 * dy / 32.).max(0.);
            let groove = ((30.2 - r2.sqrt()) * 0.58).clamp(0., 1.);
            let mut shade = 3. + (5. + 7. * z + 21. * highlight.powi(4)) * groove;
            let shaft = at - self.face;
            let cross = self.axis.cross(shaft);
            let along = self.axis.dot(shaft);
            if cross.abs() < 15.6 && along < 0. {
                let wall = (15.6 * 15.6 - cross * cross).sqrt();
                let base = along + self.shaft + self.facing * wall;
                if base > 0. {
                    let band = (1. - (base - 2.6).abs() * 0.7).max(0.);
                    shade = 5.
                        + base.min(1.)
                            * (wall / 14.).min(1.)
                            * (22. + 27. * band - 9. * cross / 15.6);
                }
            }
            Rgb(shade, shade + 1., shade + 2.)
        } else if dx * dx + ((at.y - 141.) / 0.94).powi(2) < 31.6 * 31.6 {
            // Continue the original shell grain where the old cap hid it.
            let col = self.socket + (43. + (dx + 35.) % 9.).copysign(400. - self.socket);
            let bevel = ((r2.sqrt() - 31.) / 3.8).clamp(0., 1.);
            photo.sample(col, at.y).scale(0.14 + 0.86 * bevel)
        } else {
            return None;
        };
        Some(shade.mix(Rgb(5., 5., 5.), 0.59 * (1. + edge / 5.).clamp(0., 1.)))
    }
}

#[derive(Clone, Copy)]
struct Rgb(f32, f32, f32);
impl Rgb {
    fn from(p: Rgba8Pixel) -> Self {
        Self(p.r as f32, p.g as f32, p.b as f32)
    }
    fn mix(self, other: Self, f: f32) -> Self {
        Self(
            self.0 + f * (other.0 - self.0),
            self.1 + f * (other.1 - self.1),
            self.2 + f * (other.2 - self.2),
        )
    }
    fn scale(self, f: f32) -> Self {
        Self(self.0 * f, self.1 * f, self.2 * f)
    }
    fn pixel(self) -> Rgba8Pixel {
        Rgba8Pixel {
            r: self.0 as u8,
            g: self.1 as u8,
            b: self.2 as u8,
            a: 255,
        }
    }
}

// An existing shared, premultiplied image. The whole photo stays in the
// artwork cache. Only the visible patch is sampled on the editor thread.
struct Photo<'a> {
    pixels: &'a [Rgba8Pixel],
    w: usize,
    sx: f32,
    sy: f32,
}

impl Photo<'_> {
    fn sample(&self, x: f32, y: f32) -> Rgb {
        // All samples are on the opaque interior around one of the two
        // sticks. Source bounds are checked when creating the view.
        let x = x * self.sx - 0.5;
        let y = y * self.sy - 0.5;
        let i = y as usize * self.w + x as usize;
        let f = x - x.floor();
        let row = |i: usize| Rgb::from(self.pixels[i]).mix(Rgb::from(self.pixels[i + 1]), f);
        row(i).mix(row(i + self.w), y - y.floor())
    }
}

pub(super) fn render(index: i32, position: Position, image: Image, pen: Pen) -> Image {
    let Some(&(6 | 7, cx, cy)) = FRONT.get(index as usize) else {
        return Image::default();
    };
    let x = cx as f32;
    let Some(buffer) = image.to_rgba8_premultiplied() else {
        return Image::default();
    };
    let (w, h) = (pen.width as u32, pen.height as u32);
    if buffer.width() < 16 || buffer.height() < 16 || w == 0 || w != h || w > 512 {
        return Image::default();
    }
    let photo = Photo {
        pixels: buffer.as_slice(),
        w: buffer.width() as usize,
        sx: buffer.width() as f32 / 800.,
        sy: buffer.height() as f32 / 450.,
    };
    let stick = Stick::project(x, &position);
    let tint = Rgb(
        pen.tint.red() as f32,
        pen.tint.green() as f32,
        pen.tint.blue() as f32,
    );
    let mut patch = SharedPixelBuffer::new(w, h);
    let scale = w as f32 / 112.;
    let step = scale.recip();
    let radius = pen.weight * 0.5;
    let start = Point::new(x - 56. + 0.5 * step, cy as f32 - 56. + 0.5 * step);
    for (iy, row) in patch
        .make_mut_slice()
        .chunks_exact_mut(w as usize)
        .enumerate()
    {
        let y = start.y + iy as f32 * step;
        for (ix, dest) in row.iter_mut().enumerate() {
            let at = Point::new(start.x + ix as f32 * step, y);
            let edge = stick.rim(at);
            let d = edge * scale;
            if d > radius + 0.5 {
                *dest = stick.texture(&photo, at, edge).pixel();
            } else {
                // Leave the surrounding artwork exactly as it was. The
                // original photo under the patch is never mutated.
                let alpha = (radius + 0.5 - d.abs()).clamp(0., 1.);
                let color = if d > 0. {
                    stick.texture(&photo, at, edge)
                } else if let Some(rgb) = stick.recess(&photo, at, edge) {
                    rgb
                } else if alpha > 0. {
                    photo.sample(at.x, at.y)
                } else {
                    continue;
                };
                *dest = color.mix(tint, alpha).pixel();
            }
        }
    }
    Image::from_rgba8_premultiplied(patch)
}

#[cfg(test)]
mod tests;

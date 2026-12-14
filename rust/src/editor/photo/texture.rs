//! Bilinear sampling of the shared controller artwork, in photo coordinates.
use slint::{Rgba8Pixel, SharedPixelBuffer};

#[derive(Clone, Copy)]
pub(super) struct Rgb(pub(super) f32, pub(super) f32, pub(super) f32);
impl Rgb {
    fn from(p: Rgba8Pixel) -> Self {
        Self(p.r as f32, p.g as f32, p.b as f32)
    }
    pub(super) fn mix(self, other: Self, f: f32) -> Self {
        Self(
            self.0 + f * (other.0 - self.0),
            self.1 + f * (other.1 - self.1),
            self.2 + f * (other.2 - self.2),
        )
    }
    pub(super) fn scale(self, f: f32) -> Self {
        Self(self.0 * f, self.1 * f, self.2 * f)
    }
    pub(super) fn pixel(self) -> Rgba8Pixel {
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
pub(super) struct Photo<'a> {
    pixels: &'a [Rgba8Pixel],
    w: usize,
    h: usize,
    sx: f32,
    sy: f32,
}

impl<'a> Photo<'a> {
    pub(super) fn new(buffer: &'a SharedPixelBuffer<Rgba8Pixel>) -> Option<Self> {
        if buffer.width() < 16 || buffer.height() < 16 {
            return None;
        }
        Some(Self {
            pixels: buffer.as_slice(),
            w: buffer.width() as usize,
            h: buffer.height() as usize,
            sx: buffer.width() as f32 / 800.,
            sy: buffer.height() as f32 / 450.,
        })
    }

    #[inline]
    pub(super) fn sample(&self, x: f32, y: f32) -> Rgb {
        // All samples are inside the controller. Clamp the last bilinear footprint
        // as well, so a malformed or tiny source cannot cross the final row.
        let x = (x * self.sx - 0.5).clamp(0., (self.w - 2) as f32);
        let y = (y * self.sy - 0.5).clamp(0., (self.h - 2) as f32);
        let (col, line) = (x as usize, y as usize);
        let i = line * self.w + col;
        let f = x - col as f32;
        let row = |i: usize| Rgb::from(self.pixels[i]).mix(Rgb::from(self.pixels[i + 1]), f);
        row(i).mix(row(i + self.w), y - line as f32)
    }
}

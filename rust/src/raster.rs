//! Area sampling with premultiplied alpha. Controller art is immutable RGBA8
//! in a 16:9 frame. Keep transparency at the edges when drawing small views.
use std::io::Cursor;

// At 1360 × 810 and 100% scale, the two controller photos have 361
// logical pixels of available height. Match Deck's exact default width so
// opening the map needs no background decode of either 2720 × 1530 file.
pub const THUMB: u32 = (361 * 800 + 204) / 408;
pub const MASTER: u32 = 2720;

pub fn decode(bytes: &[u8]) -> Vec<u8> {
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .expect("controller art");
    let mut data = vec![0u8; reader.output_buffer_size().expect("bounded controller art")];
    let f = reader.next_frame(&mut data).expect("decode controller art");
    assert_eq!(
        (f.width, f.height, f.color_type, f.bit_depth),
        (
            MASTER,
            MASTER * 9 / 16,
            png::ColorType::Rgba,
            png::BitDepth::Eight
        )
    );
    for [r, g, b, a] in data.as_chunks_mut::<4>().0 {
        if *a < 255 {
            let scale = |c: u8| ((u16::from(c) * u16::from(*a) + 127) / 255) as u8;
            *r = scale(*r);
            *g = scale(*g);
            *b = scale(*b);
        }
    }
    data
}

pub fn height(width: u32) -> u32 {
    (width * 9 + 8) / 16
}

/// Weight a destination pixel by exact overlap with the original pixels.
/// Integer arithmetic keeps the launch preview and live resizing identical.
pub fn resize(source: &[u8], from: u32, to: u32) -> Vec<u8> {
    let h = height(from);
    let dest_h = height(to);
    assert!(to > 0 && to <= from && from <= MASTER);
    assert_eq!(source.len(), (from * h * 4) as usize);
    if from == to {
        return source.to_vec();
    }
    let mut out = vec![0u8; (to * dest_h * 4) as usize];
    let sum = from * h;
    // The largest possible sum is 255*2720*1530, well within u32.
    let src = source.as_chunks::<4>().0;
    let mut columns = vec![[0u32; 4]; from as usize];
    for (y, row) in out.chunks_exact_mut(4 * to as usize).enumerate() {
        let start = y as u32 * h;
        let end = start + h;
        columns.fill([0; 4]);
        for j in start / dest_h..end.div_ceil(dest_h) {
            let weight = end.min((j + 1) * dest_h) - start.max(j * dest_h);
            let offset = (j * from) as usize;
            for (col, rgba) in columns.iter_mut().zip(&src[offset..]) {
                for ch in 0..4 {
                    col[ch] += u32::from(rgba[ch]) * weight;
                }
            }
        }
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let start = x as u32 * from;
            let end = start + from;
            let mut total = [sum / 2; 4];
            for i in start / to..end.div_ceil(to) {
                let weight = end.min((i + 1) * to) - start.max(i * to);
                let col = columns[i as usize];
                for ch in 0..4 {
                    total[ch] += col[ch] * weight;
                }
            }
            *pixel = total.map(|v| (v / sum) as u8);
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn area_sampler_preserves_color_and_smooths_edges() {
        let pixel = [2, 5, 7, 128u8];
        let uniform = pixel.repeat(32 * 18);
        for w in [1, 3, 11, 16, 25, 31, 32] {
            assert_eq!(
                resize(&uniform, 32, w),
                pixel.repeat((w * height(w)) as usize)
            );
        }
        let stripes = [127, 63, 31, 255u8, 0, 0, 0, 0].repeat(16 * 18);
        assert_eq!(resize(&stripes, 32, 16), [64, 32, 16, 128].repeat(16 * 9));
    }
}

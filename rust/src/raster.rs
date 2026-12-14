//! Area sampling with premultiplied alpha. Controller art is immutable RGBA8
//! in a 16:9 frame. Keep transparency at the edges when drawing small views.
use std::io::Cursor;

// At 1360 × 810 and 100% scale, the two controller photos have 361
// logical pixels of available height. Match Deck's exact default width so
// opening the map needs no background decode of either 2720 × 1530 file.
pub const THUMB: u32 = (361 * 800 + 204) / 408;
pub const MASTER: u32 = 2720;

pub fn height(width: u32) -> u32 {
    (width * 9 + 8) / 16
}

/// Stream the bundled, non-interlaced PNG straight into the final pixel
/// buffer. A full intermediate RGBA image is almost 16 MiB per controller.
pub fn render_png(bytes: &[u8], width: u32, out: &mut [u8]) {
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .expect("controller art");
    let f = reader.info();
    assert_eq!(
        (f.width, f.height, f.color_type, f.bit_depth, f.interlaced),
        (
            MASTER,
            height(MASTER),
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            false
        )
    );
    sample_rows(MASTER, width, out, |dest| {
        let line = reader
            .next_row()
            .expect("decode controller art")
            .expect("complete image");
        premultiply(line.data(), dest);
    });
}

fn premultiply(src: &[u8], dest: &mut [u8]) {
    assert_eq!(src.len(), dest.len());
    for (&[r, g, b, a], pixel) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dest.as_chunks_mut::<4>().0)
    {
        *pixel = match a {
            0 => [0; 4],
            255 => [r, g, b, a],
            _ => {
                let scale = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
                [scale(r), scale(g), scale(b), a]
            }
        };
    }
}

/// Weight a destination pixel by exact overlap with the original pixels.
/// Integer arithmetic keeps the launch preview and live resizing identical.
/// Because we only shrink, consecutive output rows share at most one input row.
pub fn sample_rows(from: u32, to: u32, out: &mut [u8], mut read: impl FnMut(&mut [u8])) {
    assert!(to > 0 && to <= from && from <= MASTER);
    let h = height(from);
    let dest_h = height(to);
    assert_eq!(out.len(), (to * dest_h * 4) as usize);
    let rows = out.chunks_exact_mut(4 * to as usize);
    if from == to {
        for row in rows {
            read(row);
        }
        return;
    }
    let sum = from * h;
    // The largest possible sum is 255*2720*1530, well within u32.
    let mut columns = vec![[0u32; 4]; from as usize];
    let mut line = vec![0u8; (from * 4) as usize];
    let mut next = 0;
    for (y, row) in rows.enumerate() {
        let start = y as u32 * h;
        let end = start + h;
        columns.fill([0; 4]);
        for j in start / dest_h..end.div_ceil(dest_h) {
            if j == next {
                read(&mut line);
                next += 1;
            }
            debug_assert_eq!(next, j + 1);
            let weight = end.min((j + 1) * dest_h) - start.max(j * dest_h);
            for (col, rgba) in columns.iter_mut().zip(line.as_chunks::<4>().0) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    fn resize(source: &[u8], from: u32, to: u32) -> Vec<u8> {
        let mut rows = source.chunks_exact(4 * from as usize);
        let mut pixels = vec![0; (4 * to * height(to)) as usize];
        sample_rows(from, to, &mut pixels, |row| {
            row.copy_from_slice(rows.next().unwrap())
        });
        assert!(rows.next().is_none());
        pixels
    }

    #[test]
    fn premultiplied_pixels_clear_invisible_color_and_round_partial_alpha() {
        let mut dst = [42; 12];
        premultiply(
            &[88, 91, 47, 0, 255, 117, 44, 128, 88, 91, 47, 255],
            &mut dst,
        );
        assert_eq!(dst, [0, 0, 0, 0, 128, 59, 22, 128, 88, 91, 47, 255]);
    }

    #[test]
    fn rows_shared_by_adjacent_pixels_are_decoded_only_once() {
        // Three source rows into two destination rows. Half of the middle
        // row contributes to each of the two outputs.
        let rows = [0, 99, 255]
            .into_iter()
            .flat_map(|v| [v; 4 * 5])
            .collect::<Vec<_>>();
        let result = resize(&rows, 5, 3);
        assert_eq!(&result[..12], &[33; 12]);
        assert_eq!(&result[12..], &[203; 12]);
    }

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

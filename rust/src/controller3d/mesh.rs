//! Software rendering. The visible triangle owns the pixel for
//! both shading and picking, including at grazing angles and through gaps.
const SHELL: u8 = 127;
const JOINT: u8 = 123;
const INSERT: u8 = 124;
const PRINT_WIDTH: usize = 512;
const PRINT_HEIGHT: usize = 160;
const EMPTY: u8 = 255;
type Vec3 = [f32; 3];
// Centres of the fitted stick covers in the display mesh's millimetres.
const STICKS: [Vec3; 2] = [[-23., -18.1, 13.4], [23., -18.1, 13.4]];

// The camera fit uses the two original 2720 × 1530 photos. Project from
// the rest pose so a label follows its button when the controller moves.
#[derive(Clone, Copy, Default)]
struct Uv {
    x: f32,
    y: f32,
    weight: f32,
    depth: f32,
}

fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn rear_photo([x, y, z]: Vec3) -> [f32; 2] {
    let back = 1.0 + 0.000221 * y + 0.001147 * z;
    [
        1360. - 12.011 * x / back,
        765. + (11.710 * y - 2.022 * z - 5.62) / back,
    ]
}

fn project([x, y, z]: Vec3, [_, ny, nz]: Vec3) -> [Uv; 2] {
    let front = 1.0 - 0.000173 * y - 0.000716 * z;
    let [u, v] = rear_photo([x, y, z]);
    [
        Uv {
            x: 1360. + 11.420 * x / front,
            y: 765. + (10.701 * y - 3.304 * z + 12.53) / front,
            depth: z + 0.309 * y,
            weight: nz + 0.30 * ny,
        },
        Uv {
            x: u,
            y: v,
            depth: -z - 0.173 * y,
            weight: -nz - 0.17 * ny,
        },
    ]
}

// Evaluate the circular lip in rest space per pixel. Interpolating a mask
// across the long narrow triangles left spokes around the socket.
fn socket(part: u8, [x, y, z]: Vec3) -> f32 {
    if matches!(part, 6 | 7) {
        return smooth(28.1, 29.6, z);
    }
    let [cx, cy, _] = STICKS[1];
    let dx = x.abs() - cx;
    let dy = y - cy;
    if z <= 15. || dx.abs() > 12. || dy.abs() > 12. {
        return 1.;
    }
    let lip = 9.15 + 1.4 * (-dy * 0.13).clamp(0., 1.);
    smooth(lip, lip + 1., (dx * dx + dy * dy).sqrt())
}

// The upper bevel is a few source pixels above its CAD edge. Keep the
// correction local so the dots and the centres of the pads stay put.
fn bevel(x: f32, y: f32) -> f32 {
    let x = (x - 1360.).abs();
    if x < 112. {
        4.3 * (1. - smooth(80., 112., x)) * (1. - smooth(8., 34., (y - 822.).abs()))
    } else {
        3.9 * smooth(126., 154., x)
            * (1. - smooth(546., 579., x))
            * (1. - smooth(24., 73., (y - 711. + 0.14 * x).abs()))
    }
}

const UPPER_AXIS: Vec3 = [-0.79, 0.05, -0.61];
const LOWER_AXIS: Vec3 = [-0.90, 0.01, -0.435];

// Keep the original print on the face, but light the rounded edge from
// its own geometry. The rear photograph already contains a second rim.
fn paddle(uv: &mut Uv, part: u8, [x, y, z]: Vec3, ray: Vec3, facing: f32) -> f32 {
    let upper = part <= 16;
    let (centre, axis, offset) = if upper {
        ([41.5, 4.4, -13.5], UPPER_AXIS, 0.)
    } else {
        ([47.6, 25.1, -22.1], LOWER_AXIS, 0.8)
    };
    let p = [x.abs(), y, z];
    let delta = [0, 1, 2].map(|i| p[i] - centre[i]);
    let radius = dot(delta, delta).sqrt();
    let r = rim_distance(p, upper);
    uv.weight = 1. - smooth(3.2, 4.6, r);
    if radius < 5. {
        // Intersect the view ray with the tangent plane, so the recessed
        // letters don't project twice onto the walls of each engraving.
        let ray = [ray[0] * x.signum(), ray[1], ray[2]];
        let blend = smooth(0.12, 0.34, dot(ray, axis));
        let dir = [0, 1, 2].map(|i| axis[i] + blend * (ray[i] - axis[i]));
        let distance =
            (offset - dot(axis, delta)) * (1. - smooth(3., 5., radius)) / dot(axis, dir).max(0.12);
        let [u, v, w] = [0, 1, 2].map(|i| p[i] + dir[i] * distance);
        [uv.x, uv.y] = rear_photo([u * x.signum(), v, w]);
    }
    let key = dot(delta, [-axis[2], -0.55, axis[0]]) * 0.12;
    let face = if upper { 32. } else { 31. + 1.52 * delta[1] } + 7. * key;
    let glint = smooth(7.59, 8.13, r) * (7. + 17. * key.max(0.));
    let side = smooth(8.08, 8.71, r);
    let edge = smooth(7.97, 8.60, r) * (1. - smooth(0.12, 0.81, facing));
    4. + (face + glint) * (1. - side) * (1. - edge)
}

// Continue the studio light across the hidden side of both paddle recesses.
fn grip_pocket(part: u8, p: Vec3, light: f32, photo: f32) -> Option<(f32, f32)> {
    if part != SHELL
        || p[2] >= 0.
        || !(28. ..62.).contains(&p[0].abs())
        || !(-11. ..40.).contains(&p[1])
    {
        return None;
    }
    let upper = rim_distance(p, true);
    let lower = rim_distance(p, false);
    let r = upper.min(lower);
    if r >= 15. {
        return None;
    }

    // Across the sloping grip in mm. Only the narrow lip follows the button.
    let across = 0.8 * p[0].abs() - 0.6 * p[2];
    let y = p[1];
    let top = (1. - smooth(45., 51., across)) * (1. - smooth(11., 15., upper));
    let bottom = (1. - smooth(54., 58., across)) * (1. - smooth(11., 15., lower));
    let hidden = top.max(bottom);
    let outward = across - if upper < lower { 42. } else { 51. };
    let lip = 0.7 * smooth(0., 7., outward) * (1. - smooth(7., 9., outward));
    let edge = smooth(8.48, 9., r - lip);
    let coverage = (1. - hidden) * edge;
    if coverage == 1. {
        return Some((coverage, light));
    }

    // Match the highlights above the upper button and below the lower one.
    let high = 4.
        + 30. * smooth(30., 39., across)
        + (1. - smooth(-7., 11., y)) * (12. + 33. * smooth(42., 48., across));
    let low = 28.
        + 11. * (1. - smooth(39., 46., across))
        + 16. * smooth(20., 32., y)
        + 33. * smooth(48., 55., across);
    let fill = high + (low - high) * smooth(10., 16., y) * smooth(33., 38., across);

    // Texture::sample blends the photo last. Normalize the remaining light
    // so partial photo coverage cannot darken the shell a second time.
    let shade = light
        + ((2. - light) * (1. - edge) + (fill - light) * hidden * edge) / (1. - photo * coverage);
    Some((coverage, shade))
}

// The raised rims are slightly offset from the engraved centres.
fn rim_distance(p: Vec3, upper: bool) -> f32 {
    let centre = if upper {
        [42., 3.94, -14.15]
    } else {
        [47.6, 24.8, -22.1]
    };
    let d = [p[0].abs() - centre[0], p[1] - centre[1], p[2] - centre[2]];
    dot(d, d).sqrt()
}

// Match the D-pad's black plastic and narrow studio highlights. The
// photographed reflections would stay on the back as the triggers rotate.
fn shoulder_light(n: Vec3, ambient: f32, bumper: bool, footprint: [f32; 2]) -> f32 {
    let len = dot(n, n).sqrt().max(0.0001);
    let [x, y, z] = n.map(|v| v / len);
    let ao = smooth(0.04, if bumper { 0.66 } else { 0.88 }, ambient);
    let strip = |d: f32, across: f32, width: f32| {
        let blur = (0.043_f32.powi(2) + (width * 0.65).powi(2)).sqrt();
        (1. - smooth(0.16, 0.39, across.abs()))
            * (203. * (0.043 / blur) * (1. - smooth(0., blur, d))
                + 31. * (1. - smooth(0.01, 0.107, d)))
    };
    let top = if y < 0. {
        strip((y + 0.70).abs(), x, footprint[1])
    } else {
        0.46 * smooth(0.48, 0.92, ambient) * strip((y - 0.56).abs() * 0.55, x, 0.55 * footprint[1])
    };
    let side = strip((x.abs() - 0.69).abs() * 0.55, y, 0.55 * footprint[0])
        * (0.75 - 0.68 * smooth(-0.24, 0.04, y));
    let rim = (1. - z.abs()).max(0.);
    (3. + 4. * z.max(0.) + 3. * (-y).max(0.).powi(4) + 18. * rim.powi(3) + top + side)
        * (0.46 + 0.54 * ao)
}

#[derive(Default, Clone, Copy)]
pub(super) struct Texture<'a> {
    pub width: usize,
    pub pixels: &'a [u8],
    pub depth: &'a [u8],
    pub ink: &'a [u8],
}

impl Texture<'_> {
    // Carry the grain of the unmarked strip above the rear logo across both sloping grips.
    fn shell_detail(&self, [x, y, z]: Vec3, photo: f32, level: f32) -> f32 {
        let across = 0.8 * x.abs() - 0.6 * z;
        if self.width < 64 || !(26. ..60.).contains(&across) {
            return 0.;
        }
        let fade = smooth(26., 32., across)
            * (1. - smooth(48., 60., across))
            * smooth(-14., -7., y)
            * (1. - smooth(35., 46., y))
            * smooth(0., 5., -z);
        let scale = self.width as f32 / 2720.;
        let u = (1360. + (y - 16.) * 12.) * scale - 0.5;
        let v = (517. + (across - 43.) * 10.) * scale - 0.5;
        let i = (u as usize + v as usize * self.width) * 4 + 1;
        let offset = 4 * ((3. * scale).round() as usize).max(1);
        let stride = 4 * self.width;
        let Some(rows) = self.pixels.get(i - offset..i + stride + offset + 5) else {
            return 0.;
        };
        let (du, dv) = (u.fract(), v.fract());
        let row = |j: usize| rows[j] as f32 * (1. - du) + rows[j + 4] as f32 * du;
        let sample = |j| row(j) * (1. - dv) + row(j + stride) * dv;

        // Remove the strip's own lighting and ease off where the photo already supplies grain.
        let mean = (sample(0) + sample(2 * offset)) * 0.5;
        let relief = (sample(offset) - mean) / (mean + 8.);
        let strength = (1. - 0.65 * photo * photo).sqrt();
        fade * strength * relief * (21. + 0.17 * level).min(29.) * smooth(2., 7., level)
    }

    // Sample within one atlas tile so that nearby labels never bleed into it.
    fn print(&self, offset: usize, width: usize, x: f32, y: f32) -> f32 {
        let axis = |at: f32, size: usize| {
            let at = (at - 0.5).clamp(0., (size - 1) as f32);
            let i = (at as usize).min(size - 2);
            (i, at - i as f32)
        };
        let (col, dx) = axis(x, width);
        let (row, dy) = axis(y, PRINT_HEIGHT / 2);
        let i = offset + row * PRINT_WIDTH + col;
        let line = |i: usize| {
            let a = self.ink[i] as f32;
            a + (self.ink[i + 1] as f32 - a) * dx
        };
        let a = line(i);
        a + (line(i + PRINT_WIDTH) - a) * dy
    }
    // Use the same markings for both stages of each trigger. The lower
    // half of the atlas holds four 128 × 80 masks in L1, R1, L2, R2 order.
    fn shoulder(&self, part: u8, [x, z]: [f32; 2], light: f32) -> f32 {
        let (cx, cz, slot) = if part < 6 {
            (39.7, 6.9, 0)
        } else {
            (40.5, -3., 2)
        };
        let dx = x.abs() - cx;
        let col = 64. - dx * x.signum() * 20.;
        let row = 40. - (z - cz + dx * 0.1) * 20.;
        if self.ink.is_empty() || !(0. ..128.).contains(&col) || !(0. ..80.).contains(&row) {
            return light;
        }
        let tile = 80 * PRINT_WIDTH + (slot + part as usize % 2) * 128;
        let shadow = self.print(tile, 128, col, row);
        let edge = (self.print(tile, 128, col, row - 2.) - shadow).max(0.);
        let mark = (0.2 * light).max(41.);
        light + (mark - light) * (shadow / 255.) + edge * 0.18
    }

    // Test each depth before interpolation. Averaging depths instead can
    // leak a button's photo onto the shell behind it.
    #[inline]
    fn visible(&self, u: f32, v: f32, depth: f32) -> f32 {
        let x = (u * DEPTH_SCALE - 0.5).clamp(0., (DEPTH_WIDTH - 2) as f32);
        let y = (v * DEPTH_SCALE - 0.5).max(0.);
        let i = y as usize * DEPTH_WIDTH + x as usize;
        // Most pixels lie on a single, unobstructed surface.
        if let Some(taps) = self.depth.get(i..i + DEPTH_WIDTH + 2) {
            let high = taps[0]
                .max(taps[1])
                .max(taps[DEPTH_WIDTH])
                .max(taps[DEPTH_WIDTH + 1]);
            if (high as f32 - 128.) * 0.5 - depth <= 0.6 {
                return 1.;
            }
        }
        let test = |i| {
            let d = (self.depth.get(i).copied().unwrap_or(0) as f32 - 128.) * 0.5;
            1. - smooth(0.6, 3.7, d - depth)
        };
        let row = |i| {
            let a = test(i);
            a + (test(i + 1) - a) * (x - x as usize as f32)
        };
        let top = row(i);
        top + (row(i + DEPTH_WIDTH) - top) * (y - y as usize as f32)
    }

    fn sample(&self, uv: Uv, shift: f32, part: u8, pocket: bool, rgb: &mut [u8; 3]) {
        let Uv {
            x: u,
            y: v,
            weight,
            depth,
        } = uv;
        if weight <= 0.01 || self.width == 0 {
            return;
        }
        let scale = self.width as f32 / 2720.;
        let x = u * scale;
        let y = (v - shift) * scale;
        if x < 0. || x >= self.width as f32 || y < 0. {
            return;
        }
        // The fitted pocket already accounts for occlusion by the paddle.
        let weight = if pocket {
            weight
        } else {
            weight * self.visible(u, v, depth)
        };
        if weight <= 0.01 {
            return;
        }
        let x = (x - 0.5).max(0.);
        let y = (y - 0.5).max(0.);
        let i = (y as usize * self.width + x as usize) * 4;
        let Some(top) = self.pixels.get(i..i + 4) else {
            return;
        };
        let mut color: [u8; 4] = top.try_into().unwrap();
        if (x as usize) + 1 < self.width {
            let j = i + self.width * 4;
            if let Some(bottom) = self.pixels.get(j..j + 8) {
                let top = &self.pixels[i..i + 8];
                let dx = x - x as usize as f32;
                let dy = y - y as usize as f32;
                color = std::array::from_fn(|k| {
                    let a = top[k] as f32 + (top[k + 4] as f32 - top[k] as f32) * dx;
                    let b = bottom[k] as f32 + (bottom[k + 4] as f32 - bottom[k] as f32) * dx;
                    (a + (b - a) * dy) as u8
                });
            }
        }
        // The rear studio light shows through both trigger gaps. Follow the
        // sloped seam and fade into the case without outlining the reflection.
        if !self.ink.is_empty() && (140. ..203.).contains(&v) {
            let offset = (u - 1360.).abs() - 405. - 0.05 * (v - 177.);
            let gap = smooth(-1.8, 0.7, offset)
                * (1. - smooth(11., 14., offset))
                * smooth(140., 153., v)
                * (1. - smooth(191., 203., v));
            for c in &mut color[..3] {
                *c = (*c as f32 - gap * c.saturating_sub(19) as f32) as u8;
            }
        }
        // The original rear artwork contains placeholder text. Sample bare
        // plastic on either side of that strip and apply the model-wide print.
        if !self.ink.is_empty() && (963. ..1043.).contains(&v) && (1104. ..1616.).contains(&u) {
            let row = v as usize - 963;
            let bare = |line: usize| {
                let pos = (line as f32 * scale) as usize * self.width + x as usize;
                self.pixels.get(4 * pos + 1).copied().unwrap_or(0) as f32
            };
            let top = bare(956 + row % 10);
            let plastic = top + (bare(1041 + row % 9) - top) * (row as f32 / 80.).powi(2);
            let ink = self.print(0, PRINT_WIDTH, u - 1104., v - 963.) / 255.;
            color[..3].fill((plastic * (1. - ink)) as u8);
        }
        if matches!(part, 15..=18) {
            // Use the photo as an ink mask. Blending its studio light into the
            // shaded face a second time puts a bright ring around the lettering.
            let luma = color[1] as f32;
            let paper = if part <= 16 {
                smooth(7., 29., luma)
            } else {
                let glare = smooth(569., 590., (u - 1360.).abs());
                smooth(7. + 16. * glare, 38. + 21. * glare, luma)
            };
            let value = 12. + (rgb[1] as f32 - 12.) * paper;
            color[..3].fill(value as u8);
        }
        let weight = weight * ((color[3] as f32 - 30.) / 215.).clamp(0., 1.);
        if weight >= 0.999 {
            rgb.copy_from_slice(&color[..3]);
        } else {
            for i in 0..3 {
                rgb[i] = (rgb[i] as f32 + (color[i] as f32 - rgb[i] as f32) * weight) as u8;
            }
        }
    }
}

// A pixel from a cap must never land on the shell behind it. Bake a small
// depth map once per source camera and reuse it across poses and resizes.
const DEPTH_WIDTH: usize = 1360;
const DEPTH_SCALE: f32 = DEPTH_WIDTH as f32 / 2720.;

fn visibility(vertices: &[Vertex], faces: &[([u16; 3], u8)], side: usize) -> Vec<u8> {
    let mut frame = Frame {
        width: DEPTH_WIDTH,
        ..Default::default()
    };
    frame.pixels.resize(
        frame.width * frame.height(),
        (f32::NEG_INFINITY, EMPTY, [0; 3]),
    );
    let points: Vec<_> = vertices
        .iter()
        .map(|v| {
            let uv = v.uv[side];
            Screen {
                x: uv.x * DEPTH_SCALE,
                y: uv.y * DEPTH_SCALE,
                z: uv.depth,
                ..Default::default()
            }
        })
        .collect();
    for &(face, tag) in faces {
        let [a, b, c] = face.map(|i| points[i as usize]);
        frame.triangle(a, b, c, tag, &Default::default());
    }
    frame
        .pixels
        .iter()
        .map(|(z, _, _)| (z * 2. + 128.).round() as u8)
        .collect()
}
struct Vertex {
    uv: [Uv; 2],
    p: Vec3,
    n: Vec3,
    ambient: f32,
    part: u8,
}

pub(super) struct Mesh {
    vertices: Vec<Vertex>,
    faces: Vec<([u16; 3], u8)>,
    fixed_faces: usize,
    pub depth: [Vec<u8>; 2],
    pub ink: Vec<u8>,
}

// Replace a stray normal only when the area-weighted neighbouring faces
// agree. Opposing faces at a seam or a sharp edge must remain distinct.
fn repair_normals(vertices: &mut [Vertex], faces: &[([u16; 3], u8)]) {
    let mut sums = vec![([0.; 3], 0.); vertices.len()];
    for &(face, _) in faces {
        let [a, b, c] = face.map(|i| vertices[i as usize].p);
        let [x, y, z] = [0, 1, 2].map(|i| b[i] - a[i]);
        let [u, v, w] = [0, 1, 2].map(|i| c[i] - a[i]);
        let normal = [v * z - w * y, w * x - u * z, u * y - v * x];
        let area = dot(normal, normal).sqrt();
        for i in face {
            let (sum, total) = &mut sums[i as usize];
            for j in 0..3 {
                sum[j] += normal[j];
            }
            *total += area;
        }
    }
    for (v, (sum, area)) in vertices.iter_mut().zip(sums) {
        let len = dot(sum, sum).sqrt();
        if len > 0. && len >= area * 0.996 && dot(v.n, sum) < 0.95 * len {
            v.n = sum.map(|x| x / len);
        }
    }
}

impl Mesh {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let (data, ink) = if let Some(body) = bytes.strip_prefix(b"PRMESH02") {
            body.split_at_checked(body.len().checked_sub(PRINT_WIDTH * PRINT_HEIGHT)?)?
        } else {
            (bytes.strip_prefix(b"PRMESH01")?, &[][..])
        };
        let count = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
        let triangles = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
        if !(3..65536).contains(&count)
            || !(1..=100_000).contains(&triangles)
            || data.len() != 8 + count * 16 + triangles * 7
        {
            return None;
        }
        let (points, indices) = data[8..].split_at(count * 16);
        let mut vertices = Vec::with_capacity(count);
        for v in points.as_chunks::<16>().0 {
            let p = [0, 4, 8].map(|i| f32::from_le_bytes(v[i..i + 4].try_into().unwrap()));
            let n = [12, 13, 14].map(|i| v[i] as i8 as f32 / 127.);
            if !p.iter().all(|x| x.abs() <= 100.)
                || !(0.95..=1.05).contains(&n.iter().map(|x| x * x).sum::<f32>())
            {
                return None;
            }
            vertices.push(Vertex {
                uv: Default::default(),
                p,
                n,
                ambient: v[15] as f32 / 255.,
                part: EMPTY,
            });
        }
        let mut faces = Vec::with_capacity(triangles);
        let mut coverage = 0.;
        let mut seen = 0u32;
        for f in indices.as_chunks::<7>().0 {
            let part = f[6];
            if !matches!(part, 0..=25 | 28 | 29 | JOINT..=SHELL) {
                return None;
            }
            if part < 30 {
                seen |= 1 << part;
            }
            let face = [0, 2, 4].map(|i| u16::from_le_bytes([f[i], f[i + 1]]));
            let mut extent = [[100f32; 3], [-100f32; 3]];
            for index in face {
                let vertex = vertices.get_mut(index as usize)?;
                // Shared boundary vertices stay attached to the case.
                if vertex.part == EMPTY || part == SHELL {
                    vertex.part = part;
                }
                for (i, x) in vertex.p.into_iter().enumerate() {
                    extent[0][i] = extent[0][i].min(x);
                    extent[1][i] = extent[1][i].max(x);
                }
            }
            // Bound raster work even if a file repeats huge overlapping faces.
            for i in 0..3 {
                coverage += (extent[1][i] - extent[0][i]).powi(2);
            }
            faces.push((face, part));
        }
        if coverage > 2_000_000. || seen != 0x33ff_ffff {
            return None;
        }
        repair_normals(&mut vertices, &faces);
        for v in &mut vertices {
            v.uv = project(v.p, v.n);
        }
        // Keep analog controls together, after the stationary surfaces.
        let moving = |&(_, id): &([u16; 3], u8)| matches!(id, 6 | 7 | 22..=25);
        faces.sort_by_key(moving);
        let fixed_faces = faces.partition_point(|f| !moving(f));
        let depth = [0, 1].map(|i| visibility(&vertices, &faces, i));
        Some(Self {
            depth,
            ink: ink.to_vec(),
            vertices,
            faces,
            fixed_faces,
        })
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) struct Pose {
    pub lit: [bool; 20],
    pub axes: [[f32; 2]; 4],
    pub click: [bool; 2],
    pub stages: bool,
}

#[derive(Clone, Copy, Default)]
struct Screen {
    x: f32,
    y: f32,
    z: f32,
    light: f32,
    uv: [Uv; 2],
    p: Vec3,
    n: Vec3,
    ambient: f32,
}

#[derive(Default)]
pub(super) struct Frame {
    width: usize,
    pixels: Vec<(f32, u8, [u8; 3])>,
    backdrop: Vec<(f32, u8, [u8; 3])>,
    last: Option<(f32, f32, Pose, [usize; 2])>,
    points: Vec<Screen>,
    ray: Vec3,
    paddle_axes: [Vec3; 4],
}

impl Frame {
    pub fn height(&self) -> usize {
        self.width * 2 / 3
    }

    pub fn hit(&self, x: f32, y: f32) -> i32 {
        if !(0. ..1.).contains(&x) || !(0. ..1.).contains(&y) {
            return -1;
        }
        let at =
            (y * self.height() as f32) as usize * self.width + (x * self.width as f32) as usize;
        match self.pixels.get(at) {
            Some((_, id, _)) if *id < 30 => *id as i32,
            _ => -1,
        }
    }

    pub fn render(
        &mut self,
        mesh: &Mesh,
        width: usize,
        yaw: f32,
        pitch: f32,
        pose: &Pose,
        textures: &[Texture; 2],
    ) {
        // Hover and selection only affect the final tint, never projection.
        let key = (yaw, pitch, *pose, textures.map(|t| t.width));
        if self.width == width && self.last == Some(key) {
            return;
        }
        // A moving stick or trigger changes only its own triangles. Reuse
        // the depth and texture of the rest of the case between samples.
        let analog = pose.axes.iter().any(|xy| *xy != [0., 0.]);
        let reuse = analog
            && self.width == width
            && !self.backdrop.is_empty()
            && self.last.is_some_and(|(y, p, previous, images)| {
                y == yaw
                    && p == pitch
                    && images == key.3
                    && previous.stages == pose.stages
                    && previous.lit == pose.lit
            });
        self.last = Some(key);
        self.width = width;
        self.pixels.resize(width * self.height(), (0., 0, [0; 3]));
        if reuse {
            self.pixels.copy_from_slice(&self.backdrop);
        } else {
            self.backdrop.clear();
            self.pixels.fill((f32::NEG_INFINITY, EMPTY, [0; 3]));
        }
        self.points.clear();
        let (sy, cy) = yaw.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        self.ray = [-sy * cp, -sp, cy * cp];
        let rotate = |[x, y, z]: Vec3| {
            let depth = cy * z - sy * x;
            [cy * x + sy * z, cp * y + sp * depth, cp * depth - sp * y]
        };
        self.paddle_axes = std::array::from_fn(|i| {
            let [x, y, z] = if i < 2 { UPPER_AXIS } else { LOWER_AXIS };
            rotate([if i % 2 == 0 { x } else { -x }, y, z])
        });
        let tilt = [0, 1].map(|i| {
            let [x, y] = pose.axes[i];
            let len = x.hypot(y);
            let (s, c) = (len.min(1.) * 0.35).sin_cos();
            let d = len.max(0.0001);
            (x / d, y / d, s, c)
        });
        let mut min = [f32::MAX; 2];
        let mut max = [f32::MIN; 2];
        for v in &mesh.vertices {
            let mut p = v.p;
            let mut n = v.n;
            let id = v.part as usize;
            if matches!(id, 6 | 7) {
                let i = id - 6;
                let (dx, dy, s, c) = tilt[i];
                let turn = |point: &mut Vec3, [x, y, z]: Vec3| {
                    let distance = (point[0] - x) * dx + (point[1] - y) * dy;
                    let offset = distance * (c - 1.) + (point[2] - z) * s;
                    point[0] += offset * dx;
                    point[1] += offset * dy;
                    point[2] = z + (point[2] - z) * c - distance * s;
                };
                // Keep the underside of the cap clear of the lip at full tilt.
                p[2] -= 0.55 * f32::from(pose.click[i]);
                turn(&mut p, STICKS[i]);
                turn(&mut n, [0.; 3]);
            } else if matches!(id, 22..=25) {
                p[1] += pose.axes[2 + id % 2][0] * 2.4;
            } else if id < 20 && pose.lit[id] {
                if (15..=18).contains(&id) {
                    p[2] += 1.2;
                } else if matches!(id, 4 | 5) {
                    p[1] += 0.65;
                } else {
                    p[2] -= 0.65;
                }
            }
            let [x, y, z] = rotate(p);
            // Interpolate the two lens fits as the controller turns.
            let back = (1. - cy) * 0.5;
            let distance = 1.0 - (0.000735 + 0.000434 * back) * z + 0.000044 * y;
            let x = x / distance;
            let y = y * (0.982 + 0.008 * back) / distance;
            let [nx, ny, nz] = rotate(n);
            // Never recenter the case on a moving cap.
            if !matches!(id, 6 | 7 | 22..=25) {
                min[0] = min[0].min(x);
                min[1] = min[1].min(y);
                max[0] = max[0].max(x);
                max[1] = max[1].max(y);
            }
            let key = (0.74 * nz - 0.35 * nx - 0.57 * ny).max(0.);
            let gloss = (0.89 * nz - 0.16 * nx - 0.427 * ny).max(0.);
            let rim = (1. - nz.abs()).max(0.);
            let specular = match id {
                0..=3 | 11..=14 => 320. * gloss.powi(60),
                4 | 5 | 22..=25 => 0.,
                6 | 7 | 20 | 21 => 38. * gloss.powi(14),
                _ => 75. * gloss.powi(16),
            };
            let light = if v.part == INSERT {
                v.ambient * (115. + 90. * nz.max(0.) + 60. * key)
            } else if matches!(id, 6 | 7) && v.p[2] < 28. {
                // Glossy black stick cover, under the matte cap.
                let reflection = (nz * 0.835 - 0.48 * ny + 0.27 * nx.abs()).max(0.);
                let shadow = ((p[2] - 20.9) * 0.24).clamp(0.05, 1.);
                (6. + 13. * key + 122. * reflection.powi(34) + 18. * rim.powi(3)) * shadow
            } else {
                (16. + 40. * key + specular * 0.55 + 46. * rim.powi(3) + 17. * nx.max(0.))
                    * (0.12 + 0.88 * v.ambient)
            };
            self.points.push(Screen {
                x,
                y,
                z,
                light,
                uv: v.uv,
                p: v.p,
                n: [nx, ny, nz],
                ambient: v.ambient,
            });
        }
        let w = width as f32;
        let h = self.height() as f32;
        let scale = (w / (max[0] - min[0]).max(160.)).min(h / (max[1] - min[1]).max(108.)) * 0.94;
        for p in &mut self.points {
            p.x = (p.x - (min[0] + max[0]) * 0.5) * scale + w * 0.5;
            p.y = (p.y - (min[1] + max[1]) * 0.5) * scale + h * 0.5;
        }
        let (case, controls) = mesh.faces.split_at(mesh.fixed_faces);
        if !reuse {
            for &(face, tag) in case {
                let [a, b, c] = face.map(|i| self.points[i as usize]);
                self.triangle(a, b, c, tag, textures);
            }
            if analog {
                self.backdrop.clone_from(&self.pixels);
            }
        }
        for &(face, tag) in controls {
            let [a, b, c] = face.map(|i| self.points[i as usize]);
            let tag = if !pose.stages && matches!(tag, 24 | 25) {
                tag - 2
            } else {
                tag
            };
            self.triangle(a, b, c, tag, textures);
        }
    }

    fn triangle(&mut self, a: Screen, b: Screen, c: Screen, id: u8, textures: &[Texture; 2]) {
        let (bx, by, cx, cy) = (b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y);
        let area = bx * cy - by * cx;
        if area >= -0.0001 {
            return;
        }
        let x0 = a.x.min(b.x).min(c.x) as usize;
        let x1 = (a.x.max(b.x).max(c.x).ceil() as usize).min(self.width);
        let y0 = a.y.min(b.y).min(c.y) as usize;
        let y1 = (a.y.max(b.y).max(c.y).ceil() as usize).min(self.height());
        let (u, v, s, t) = (cy / area, -cx / area, -by / area, bx / area);
        let finish = match id {
            0..=3 | 11..=14 => 0.57,
            6 | 7 => 0.69,
            20 | 21 => 0.82,
            8 | 9 | 15..=19 => 0.76,
            _ => 1.,
        };
        let shoulder = matches!(id, 4 | 5 | 22..=25);
        let paddle_button = matches!(id, 15..=18);
        // The paddle faces need grain even at normal size. Elsewhere the
        // photograph carries the fine detail once 1/12 mm cells are subpixel.
        let grain = if paddle_button {
            0.00073
        } else if matches!(id, SHELL | 28 | 29) {
            0.00047 * smooth(0.2, 1., self.width as f32 / (170. * 12.))
        } else {
            0.
        };
        let dots_or_pad = matches!(id, 19..=21);
        // The two source-camera depth passes run before any display pose is set.
        let depth_only = self.last.is_none();
        let use_photo = !shoulder && !matches!(id, JOINT | INSERT);
        let sample_photo = [0, 1].map(|i| {
            let high = a.uv[i].weight.max(b.uv[i].weight).max(c.uv[i].weight);
            use_photo
                && textures[i].width > 0
                && match i {
                    0 => !paddle_button && high > if dots_or_pad { 0.04 } else { 0.12 },
                    _ => paddle_button || (!dots_or_pad && high > 0.12),
                }
        });
        // Filter glints narrower than a pixel, especially along steep side walls.
        let footprint = if shoulder {
            [0, 1].map(|i| {
                let (db, dc) = (b.n[i] - a.n[i], c.n[i] - a.n[i]);
                (db * u + dc * s).abs() + (db * v + dc * t).abs()
            })
        } else {
            [0.; 2]
        };
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - a.y;
            let row = y * self.width;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - a.x;
                let k = dx * u + dy * v;
                let l = dx * s + dy * t;
                if k < 0. || l < 0. || k + l > 1. {
                    continue;
                }
                let depth = a.z + (b.z - a.z) * k + (c.z - a.z) * l;
                let pixel = &mut self.pixels[row + x];
                if depth > pixel.0 {
                    if depth_only {
                        *pixel = (depth, id, [0; 3]);
                        continue;
                    }
                    let mix = |a: f32, b: f32, c: f32| a + (b - a) * k + (c - a) * l;
                    let p = [0, 1, 2].map(|i| mix(a.p[i], b.p[i], c.p[i]));
                    let normal = || [0, 1, 2].map(|i| mix(a.n[i], b.n[i], c.n[i]));
                    let ao = || mix(a.ambient, b.ambient, c.ambient);
                    let uv = |i: usize| {
                        let (a, b, c) = (a.uv[i], b.uv[i], c.uv[i]);
                        Uv {
                            x: mix(a.x, b.x, c.x),
                            y: mix(a.y, b.y, c.y),
                            depth: mix(a.depth, b.depth, c.depth),
                            weight: mix(a.weight, b.weight, c.weight),
                        }
                    };
                    let mut light = mix(a.light, b.light, c.light) * finish;
                    let mut rear = uv(1);
                    let mask = socket(id, p);
                    let mut pocket = false;
                    if paddle_button {
                        light = paddle(
                            &mut rear,
                            id,
                            p,
                            self.ray,
                            dot(normal(), self.paddle_axes[id as usize - 15]),
                        );
                    } else if shoulder {
                        let level = shoulder_light(normal(), ao(), id < 6, footprint);
                        light = textures[1].shoulder(id, [p[0], p[2]], level);
                    } else if dots_or_pad {
                        light = 3.;
                    } else {
                        rear.weight = smooth(0.12, 0.59, rear.weight) * mask;
                        if let Some((coverage, shade)) = grip_pocket(id, p, light, rear.weight) {
                            pocket = true;
                            rear.weight *= coverage;
                            light = shade;
                        }
                    }
                    if grain > 0. && !pocket {
                        // Offset the bounded coordinates to get floor with one truncation.
                        let [x, y, z] = p.map(|s| ((s * 12. + 2048.) as u32).wrapping_sub(2048));
                        let h = x.wrapping_mul(0x9e3779b9)
                            ^ y.wrapping_mul(0x85ebca6b)
                            ^ z.wrapping_mul(0xc2b2ae35);
                        let noise = (h.wrapping_mul(0x27d4eb2d) >> 24) as f32 - 127.5;
                        light *= 1. + noise * grain;
                    }
                    let light = if id == JOINT { 5 } else { light as u8 };
                    let mut rgb = if id == INSERT && light > 90 {
                        [light, light - light / 16, light - light / 6]
                    } else if shoulder {
                        [light; 3]
                    } else {
                        [light, light, light.saturating_add(1)]
                    };
                    if sample_photo[0] {
                        let mut front = uv(0);
                        front.weight = if dots_or_pad {
                            smooth(0.04, 0.25, front.weight)
                        } else {
                            smooth(0.12, 0.59, front.weight) * mask
                        };
                        let shift =
                            if (id == SHELL || dots_or_pad) && (540. ..856.).contains(&front.y) {
                                bevel(front.x, front.y)
                            } else {
                                0.
                            };
                        textures[0].sample(front, shift, id, false, &mut rgb);
                    }
                    if sample_photo[1] {
                        textures[1].sample(rear, 0., id, pocket, &mut rgb);
                    }
                    if matches!(id, 6 | 7) && mask > 0. {
                        let dx = p[0].abs() - STICKS[1][0];
                        let dy = p[1] - STICKS[1][1];
                        let disc = 1. - smooth(36., 49., dx * dx + dy * dy);
                        let value = rgb[1] as f32;
                        let matte = 0.63 * value + 7. + disc * (19. - 0.24 * value);
                        rgb.fill((value + mask * (matte - value)) as u8);
                    }
                    // The rear photo projects the trigger's reflection onto the curved socket.
                    if id == SHELL && p[0].abs() > 54. && p[1] < -30. {
                        let [x, y, z] = p;
                        let rim = smooth(54., 59., x.abs())
                            * (1. - smooth(62., 66., x.abs()))
                            * (1. - smooth(-38.5, -32., y + 0.28 * z.max(-3.)))
                            * (1. - smooth(14., 18., z));
                        let wall = 8. + 46. * smooth(60.35, 62.5, x.abs()) + 6. * ao();
                        for c in &mut rgb {
                            *c = (*c as f32 + (wall - *c as f32) * rim) as u8;
                        }
                    }
                    if id == SHELL && p[2] < 0. && p[1] > -14. && p[1] < 46. {
                        let detail = textures[1].shell_detail(p, rear.weight, rgb[1] as f32);
                        rgb = rgb.map(|v| (v as f32 + detail + 0.5) as u8);
                    }
                    *pixel = (depth, id, rgb);
                }
            }
        }
    }

    pub fn paint(
        &self,
        rgba: &mut [u8],
        tints: &[Option<[u8; 3]>; 30],
        outline: &[bool; 30],
    ) -> [[f32; 4]; 30] {
        let (w, h) = (self.width, self.height());
        let mut bounds = [[w, h, 0, 0]; 30];
        let line = (w / 370).clamp(1, 3);
        for (i, (_, id, mut rgb)) in self.pixels.iter().copied().enumerate() {
            if id == EMPTY {
                continue;
            }
            if id < 30 {
                let (x, y) = (i % w, i / w);
                let b = &mut bounds[id as usize];
                b[0] = b[0].min(x);
                b[1] = b[1].min(y);
                b[2] = b[2].max(x + 1);
                b[3] = b[3].max(y + 1);
                if x >= line && y >= line && x + line < w && y + line < h {
                    let rim = |d: usize| {
                        [i - d, i + d, i - w * d, i + w * d]
                            .iter()
                            .any(|&j| self.pixels[j].1 != id)
                    };
                    if let Some(accent) = tints[id as usize] {
                        rgb = if rim(line) {
                            accent
                        } else if outline[id as usize] {
                            rgb
                        } else {
                            [0, 1, 2].map(|channel| {
                                (u16::from(rgb[channel]) * 3 / 4 + u16::from(accent[channel]) / 3)
                                    .min(255) as u8
                            })
                        };
                    }
                }
            }
            rgba[4 * i..4 * i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        let (wf, hf) = (w as f32, h as f32);
        bounds.map(|[x, y, r, b]| {
            if r <= x + 2 || b <= y + 2 {
                [0.; 4]
            } else {
                [
                    x as f32 / wf,
                    y as f32 / hf,
                    (r - x) as f32 / wf,
                    (b - y) as f32 / hf,
                ]
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut data = b"PRMESH01".to_vec();
        data.extend(3u32.to_le_bytes());
        data.extend(28u32.to_le_bytes());
        for point in [[-25f32, -25., 0.], [0., 25., 0.], [25., -25., 0.]] {
            for x in point {
                data.extend(x.to_le_bytes());
            }
            data.extend([0, 0, 127, 255]);
        }
        for part in (0..=25).chain([28, 29]) {
            data.extend([0, 0, 1, 0, 2, 0, part]);
        }
        data
    }

    #[test]
    fn printed_pack_requires_complete_masks_and_known_parts() {
        let mut bytes = sample();
        assert!(Mesh::parse(&bytes).unwrap().ink.is_empty());
        bytes[7] = b'2';
        bytes[12] = 30;
        for part in [JOINT, INSERT] {
            bytes.extend([0, 0, 1, 0, 2, 0, part]);
        }
        let end = bytes.len();
        bytes.resize(end + PRINT_WIDTH * PRINT_HEIGHT, 255);
        assert_eq!(Mesh::parse(&bytes).unwrap().ink, &bytes[end..]);
        assert!(Mesh::parse(&bytes[..bytes.len() - 1]).is_none());
        bytes[end - 1] = JOINT - 1;
        assert!(Mesh::parse(&bytes).is_none());
        bytes[end - 1] = INSERT;
        bytes.push(0);
        assert!(Mesh::parse(&bytes).is_none());
    }

    #[test]
    fn printed_edges_interpolate_without_crossing_tiles() {
        let mut ink = vec![0; PRINT_WIDTH * PRINT_HEIGHT];
        let start = PRINT_WIDTH * 80;
        ink[start..start + 2].copy_from_slice(&[80, 160]);
        ink[start + 128] = 255;
        let texture = Texture {
            ink: &ink,
            ..Default::default()
        };
        assert_eq!(texture.print(start, 128, 1., 1.), 60.);
        assert_eq!(texture.print(start, 128, 127.99, 0.), 0.);
        assert_eq!(texture.print(0, PRINT_WIDTH, 0., 79.99), 0.);
    }

    #[test]
    fn shoulder_marks_follow_the_button_and_both_trigger_stages() {
        let mut ink = vec![0; PRINT_WIDTH * PRINT_HEIGHT];
        for slot in 0..4 {
            for y in [119, 120] {
                let start = y * PRINT_WIDTH + slot * 128 + 63;
                ink[start..start + 2].fill(50 * (1 + slot as u8));
            }
        }
        let texture = Texture {
            ink: &ink,
            ..Default::default()
        };
        for (part, x, z, slot) in [
            (4, -39.7, 6.9, 0),
            (5, 39.7, 6.9, 1),
            (22, -40.5, -3., 2),
            (23, 40.5, -3., 3),
            (24, -40.5, -3., 2),
            (25, 40.5, -3., 3),
        ] {
            let level = texture.shoulder(part, [x, z], 255.);
            assert!((level - (255. - 40. * (slot + 1) as f32)).abs() < 0.01);
        }
    }

    #[test]
    fn rejects_incomplete_nonfinite_oversized_or_invalid_geometry() {
        let bytes = sample();
        assert!(Mesh::parse(&bytes).is_some());
        for end in 0..bytes.len() {
            assert!(Mesh::parse(&bytes[..end]).is_none());
        }
        for (offset, value) in [
            (0, 0),
            (8, 255),
            (15, 255),
            (30, 0),
            (64, 3),
            (70, 26),
            (70, 1),
        ] {
            let mut corrupt = bytes.clone();
            corrupt[offset] = value;
            assert!(Mesh::parse(&corrupt).is_none(), "byte {offset}");
        }
        let mut corrupt = bytes;
        corrupt[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(Mesh::parse(&corrupt).is_none());
    }

    #[test]
    fn picks_the_visible_face_and_splits_the_trigger_stages() {
        let mut mesh = Mesh::parse(&sample()).unwrap();
        let mut frame = Frame::default();
        let mut pose = Pose::default();
        frame.render(&mesh, 150, 0., 0., &pose, &Default::default());
        assert_eq!(frame.hit(0.5, 0.5), 0);
        assert_eq!(frame.hit(0., 0.), -1);
        assert_eq!(frame.hit(1., 0.5), -1);
        assert_eq!(frame.hit(f32::NAN, 0.5), -1);
        let mut front = frame.points.clone();
        for v in &mut front {
            v.z += 1.;
        }
        frame.triangle(front[0], front[1], front[2], 10, &Default::default());
        assert_eq!(frame.hit(0.5, 0.5), 10);
        frame.render(&mesh, 150, 180., 0., &pose, &Default::default());
        assert_eq!(frame.hit(0.5, 0.5), -1);
        mesh.faces[0].1 = 24;
        mesh.fixed_faces = 0;
        frame.render(&mesh, 150, 0., 0., &pose, &Default::default());
        assert_eq!(frame.hit(0.5, 0.5), 22);
        pose.stages = true;
        frame.render(&mesh, 150, 0., 0., &pose, &Default::default());
        assert_eq!(frame.hit(0.5, 0.5), 24);
    }
    #[test]
    fn stick_photos_stop_at_the_cap_and_resume_on_the_case() {
        for (part, [x, y, _]) in [6, 7].into_iter().zip(STICKS) {
            for (r, z) in [(5., 24.7), (8., 22.9), (8., 28.), (10.1, 20.6), (12., 16.5)] {
                for sign in [-1., 1.] {
                    assert_eq!(socket(part, [x, y + r * sign, z]), 0.);
                }
            }
            assert_eq!(socket(SHELL, [x, y + 9., 23.7]), 0.);
            assert_eq!(socket(part, [x, y, 31.2]), 1.);
            assert_eq!(socket(SHELL, [x, y - 12., 23.]), 1.);
        }
    }

    #[test]
    fn photos_follow_the_correct_surface_and_respect_occlusion() {
        let [front, rear] = project([0., -29.6, 24.8], [0., 0., 1.]);
        assert!((front.x - 1360.).abs() < 1. && (front.y - 374.).abs() < 2.);
        assert!(rear.weight < 0.);
        let [_, rear] = project([6.6, -38.6, -4.6], [0., 0., -1.]);
        assert!((rear.x - 1279.).abs() < 2. && (rear.y - 312.).abs() < 3.);
        let uv = Uv {
            weight: 1.,
            ..Default::default()
        };
        let mut pixel = [0; 3];
        let mut photo = Texture {
            width: 1,
            pixels: &[12, 32, 56, 255],
            depth: &[138],
            ink: &[],
        };
        photo.sample(uv, 0., SHELL, false, &mut pixel);
        assert_eq!(pixel, [0; 3]);
        photo.depth = &[128];
        photo.sample(uv, 0., SHELL, false, &mut pixel);
        assert_eq!(pixel, [12, 32, 56]);
    }

    #[test]
    fn grip_grain_uses_photo_detail_without_copying_its_brightness() {
        let mut pixels = vec![100; 272 * 153 * 4];
        fn rear(pixels: &[u8]) -> Texture<'_> {
            Texture {
                width: 272,
                pixels,
                ..Default::default()
            }
        }
        let p = [41., 16., -17.];
        assert_eq!(rear(&pixels).shell_detail(p, 0., 40.), 0.);
        // A bright fleck in the centre of the sampled strip, at 1/10 scale.
        pixels[(51 * 272 + 136) * 4 + 1] = 150;
        let photo = rear(&pixels);
        let grain = photo.shell_detail(p, 0., 40.);
        assert!(grain > 0.);
        assert_eq!(photo.shell_detail([-41., 16., -17.], 0., 40.), grain);
        assert!(photo.shell_detail(p, 1., 40.) < grain);
        assert_eq!(photo.shell_detail(p, 0., 2.), 0.);
    }

    #[test]
    fn grip_texture_reaches_the_outer_lip_on_both_sides() {
        for side in [-1., 1.] {
            for p in [[49. * side, 4., -21.5], [54. * side, 24.6, -29.]] {
                assert_eq!(grip_pocket(SHELL, p, 42., 1.), Some((1., 42.)));
                assert_eq!(grip_pocket(15, p, 42., 1.), None);
            }
            // This part of the shell is behind the photographed lower button.
            let (photo, shade) = grip_pocket(SHELL, [44.8 * side, 23.4, -13.3], 42., 1.).unwrap();
            assert_eq!(photo, 0.);
            assert!(shade > 29. && shade < 42.);
        }
    }

    #[test]
    fn grip_light_stays_continuous_across_the_photo_blend() {
        let p = [42., -8., -14.15];
        let (coverage, expected) = grip_pocket(SHELL, p, 40., 0.).unwrap();
        assert!(coverage > 0. && coverage < 1.);
        for weight in [0.25, 0.5, 0.75, 1.] {
            let (coverage, shade) = grip_pocket(SHELL, p, 40., weight).unwrap();
            let result = shade + (40. - shade) * weight * coverage;
            assert!((expected - result).abs() < 0.001);
        }
    }

    #[test]
    fn paddle_photo_only_darkens_ink_even_at_partial_coverage() {
        for part in 15..=18 {
            for weight in [0., 0.25, 0.5, 0.75, 1.] {
                let uv = Uv {
                    weight,
                    ..Default::default()
                };
                let mut pixel = [32; 3];
                let mut photo = Texture {
                    width: 1,
                    pixels: &[70, 70, 70, 255],
                    depth: &[128],
                    ink: &[],
                };
                photo.sample(uv, 0., part, false, &mut pixel);
                assert_eq!(pixel, [32; 3]);
                photo.pixels = &[2, 2, 2, 255];
                photo.sample(uv, 0., part, false, &mut pixel);
                assert_eq!(pixel, [(32. - 20. * weight) as u8; 3]);
            }
        }
    }

    #[test]
    fn triggers_and_bumpers_have_black_faces_and_glossy_edges() {
        for bumper in [true, false] {
            assert!(shoulder_light([0., 0., 1.], 1., bumper, [0.; 2]) < 12.);
            let normal = [0., -0.70, 0.714];
            assert!(shoulder_light(normal, 1., bumper, [0.; 2]) > 180.);
            assert!(shoulder_light(normal, 1., bumper, [0.3; 2]) < 100.);
        }
    }
}

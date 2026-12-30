//! The optional model is only read when the desktop editor opens.
use crate::ui::{App, Camera, Cap, Controller3D, Point, Position, Scene};
use slint::{ComponentHandle, Image, Model, ModelExt, ModelRc, SharedPixelBuffer};
use std::{cell::RefCell, fs, io::Read, path::Path, rc::Rc};

mod mesh;
use mesh::{Frame, Mesh, Pose, Texture};

fn load(folder: &Path) -> Option<Mesh> {
    let dir = folder.join("controller-3d");
    let path = dir.join("controller.mesh");
    if !dir.symlink_metadata().ok()?.is_dir() || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(2_000_001)
        .read_to_end(&mut bytes)
        .ok()?;
    Mesh::parse(&bytes)
}

#[derive(Default)]
pub(crate) struct Cache(Rc<RefCell<Frame>>);
impl Cache {
    pub(crate) fn clear(&self) {
        *self.0.borrow_mut() = Frame::default();
    }
}

pub fn bind(app: &App) -> Option<Cache> {
    // Keep downloaded assets outside Linux's installer-managed tree.
    let mesh = padrelay::profiles::root()
        .ok()
        .and_then(|dir| load(&dir))
        .or_else(|| load(std::env::current_exe().ok()?.parent()?))?;
    let view = app.global::<Controller3D>();
    let frame = Rc::new(RefCell::new(Frame::default()));
    let last = frame.clone();
    view.on_hit(move |_picture, x, y| last.borrow().hit(x, y));
    let cache = Cache(frame.clone());
    view.on_draw(move |camera, front, rear, positions| {
        draw(
            &mesh,
            &mut frame.borrow_mut(),
            camera,
            front,
            rear,
            positions,
        )
    });
    view.set_available(true);
    Some(cache)
}

fn draw(
    mesh: &Mesh,
    frame: &mut Frame,
    camera: Camera,
    front: ModelRc<Point>,
    rear: ModelRc<Point>,
    positions: ModelRc<Position>,
) -> Scene {
    // Clearing the photos on minimize invalidates the scene binding too.
    // Do not allocate another depth buffer for the now-hidden controller.
    if camera.front_photo.size().width == 0 || camera.rear_photo.size().width == 0 {
        return Scene {
            picture: Image::default(),
            areas: ModelRc::from(vec![Cap::default(); 30].as_slice()),
        };
    }
    let mut pose = Pose::default();
    let mut colors = [None; 30];
    let mut outline = [false; 30];
    for side in [front, rear] {
        for i in 0..side.row_count() {
            let Some(p) = side.row_data_tracked(i) else {
                continue;
            };
            let id = p.id as usize;
            if id >= colors.len() || (!camera.stages && matches!(id, 24 | 25)) {
                continue;
            }
            // Touches and grip lights only affect tint. Stick travel has its own pose.
            if id < pose.lit.len() && !matches!(id, 6 | 7) {
                pose.lit[id] = p.lit;
            }
            colors[id] = if p.lit {
                Some(camera.live)
            } else if [camera.chosen, camera.secondary].contains(&p.id) {
                Some(camera.accent)
            } else if p.id == camera.near {
                Some(camera.main)
            } else if p.changed || p.switcher {
                outline[id] = true;
                Some(if p.switcher {
                    camera.live
                } else {
                    camera.accent
                })
            } else {
                None
            };
        }
    }
    // Only sticks and triggers move geometry. Ignore trackpad coordinates.
    for (i, row) in [0, 1, 4, 5].into_iter().enumerate() {
        if let Some(p) = positions.row_data_tracked(row) {
            pose.axes[i] = [p.dx as f32 * 0.01, p.dy as f32 * 0.01];
            if i < 2 {
                pose.click[i] = p.clicked;
            }
        }
    }
    pose.stages = camera.stages;
    let sources =
        [&camera.front_photo, &camera.rear_photo].map(|image| image.to_rgba8_premultiplied());
    let textures = [0, 1].map(|side| {
        let Some(source) = &sources[side] else {
            return Texture::default();
        };
        Texture {
            width: source.width() as usize,
            pixels: source.as_bytes(),
            depth: &mesh.depth[side],
            ink: if side == 1 { &mesh.ink } else { &[] },
        }
    });
    // Turning the whole shell is much costlier than moving a cached stick.
    // Resolve at full quality once the drag ends and both HD photos arrive.
    let live = pose.axes.iter().any(|xy| *xy != [0., 0.]);
    let ready = textures
        .iter()
        .all(|t| t.width == crate::raster::MASTER as usize);
    let (width, supersample) = frame_size(camera.pixels, camera.moving, live || !ready);
    frame.render(mesh, width, camera.yaw, camera.pitch, &pose, &textures);
    let mut buffer = SharedPixelBuffer::new(width as u32, frame.height() as u32);
    let tints = colors.map(|c| c.map(|v| [v.red(), v.green(), v.blue()]));
    let areas =
        frame
            .paint(buffer.make_mut_bytes(), &tints, &outline)
            .map(|[left, top, wide, tall]| Cap {
                left,
                top,
                wide,
                tall,
            });
    // The software backend samples scaled images at pixel centres. Resolve
    // four samples here so thin legends and diagonal seams stay continuous.
    if supersample {
        let mut resolved = SharedPixelBuffer::new(width as u32 / 2, frame.height() as u32 / 2);
        let rows = buffer.as_bytes().chunks_exact(width * 8);
        for (pair, output) in rows.zip(resolved.make_mut_bytes().chunks_exact_mut(width * 2)) {
            let (a, b) = pair.split_at(width * 4);
            for ((top, bottom), dest) in a
                .as_chunks::<8>()
                .0
                .iter()
                .zip(b.as_chunks::<8>().0)
                .zip(output.as_chunks_mut::<4>().0)
            {
                for i in 0..4 {
                    let sum = u16::from(top[i])
                        + u16::from(top[i + 4])
                        + u16::from(bottom[i])
                        + u16::from(bottom[i + 4]);
                    dest[i] = ((sum + 2) / 4) as u8;
                }
            }
        }
        buffer = resolved;
    }

    Scene {
        picture: Image::from_rgba8_premultiplied(buffer),
        areas: ModelRc::from(areas.as_slice()),
    }
}

fn frame_size(pixels: i32, rotating: bool, preview: bool) -> (usize, bool) {
    let width = pixels.clamp(90, 1080) as usize;
    if rotating {
        (width.min(540), false)
    } else if preview {
        (width.min(840), false)
    } else {
        (width * 2, true)
    }
}

#[test]
fn rotation_and_loading_only_reduce_temporary_frames() {
    assert_eq!(frame_size(1200, true, false), (540, false));
    assert_eq!(frame_size(1200, false, true), (840, false));
    assert_eq!(frame_size(1200, false, false), (2160, true));
    assert_eq!(frame_size(420, false, false), (840, true));
}

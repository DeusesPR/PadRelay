//! Keep the editor responsive during DPI changes and window resizes. Only
//! the drawing worker decodes full size artwork. Input never waits on it.
use crate::{
    raster::{self, MASTER, THUMB},
    ui::App,
};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

const ORIGINALS: [&[u8]; 2] = [
    include_bytes!("../../standalone/art/front.png"),
    include_bytes!("../../standalone/art/rear.png"),
];
const PREVIEWS: [&[u8]; 2] = [
    include_bytes!(concat!(env!("OUT_DIR"), "/front.rgba")),
    include_bytes!(concat!(env!("OUT_DIR"), "/rear.rgba")),
];
fn pixels(bytes: &[u8], width: u32) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(bytes, width, raster::height(width))
}
fn frame(side: usize, width: u32) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut buffer = SharedPixelBuffer::new(width, raster::height(width));
    if width <= THUMB {
        let (lines, _) = PREVIEWS[side].as_chunks::<{ (THUMB * 4) as usize }>();
        let mut rows = lines.iter();
        raster::sample_rows(THUMB, width, buffer.make_mut_bytes(), |row| {
            row.copy_from_slice(rows.next().expect("complete preview"))
        });
    } else {
        raster::render_png(ORIGINALS[side], width, buffer.make_mut_bytes());
    }
    buffer
}

#[derive(Default)]
struct Side {
    current: u32,
    cache: VecDeque<(u32, Image)>,
}
impl Side {
    fn put(&mut self, width: u32, image: Image) {
        // Two sizes per side, such as Controls and a guide, capped for HiDPI.
        let max = if width > 1600 { 1 } else { 2 };
        while self.cache.len() >= max {
            self.cache.pop_back();
        }
        self.cache.push_front((width, image));
    }
    fn find(&mut self, width: u32) -> Option<Image> {
        let i = self.cache.iter().position(|(w, _)| *w == width)?;
        let entry = self.cache.remove(i)?;
        self.cache.push_front(entry.clone());
        Some(entry.1)
    }
}

struct Ready {
    side: usize,
    width: u32,
    buffer: SharedPixelBuffer<Rgba8Pixel>,
}
pub struct Art {
    scene: Option<crate::controller3d::Cache>,
    sides: [Side; 2],
    request: Sender<[u32; 2]>,
    ready: Receiver<Ready>,
    pending: [u32; 2],
    since: Instant,
    sent: bool,
}

fn show(app: &App, side: usize, image: Image) {
    let art = app.global::<crate::ui::Highlight>();
    if side == 0 {
        art.set_front_photo(image);
    } else {
        art.set_rear_photo(image);
    }
}

impl Art {
    pub fn new(app: &App) -> Self {
        let scene = crate::controller3d::bind(app);
        let (request, work) = mpsc::channel::<[u32; 2]>();
        let (done, ready) = mpsc::sync_channel(2);
        // If the worker cannot start, the embedded previews still work.
        let _ = std::thread::Builder::new()
            .name("controller-art".into())
            .spawn(move || {
                while let Ok(mut widths) = work.recv() {
                    loop {
                        if let Some(last) = work.try_iter().last() {
                            widths = last;
                        }
                        let Some(side) = widths.iter().position(|w| *w != 0) else {
                            break;
                        };
                        let width = widths[side];
                        widths[side] = 0;
                        let buffer = frame(side, width);
                        if done
                            .send(Ready {
                                side,
                                width,
                                buffer,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            });
        let mut art = Self {
            scene,
            sides: Default::default(),
            request,
            ready,
            pending: [0; 2],
            since: Instant::now(),
            sent: true,
        };
        for i in 0..2 {
            art.preview(app, i);
        }
        art
    }
    fn preview(&mut self, app: &App, i: usize) {
        let image = Image::from_rgba8_premultiplied(pixels(PREVIEWS[i], THUMB));
        self.sides[i].put(THUMB, image.clone());
        show(app, i, image);
        self.sides[i].current = THUMB;
    }
    pub fn tick(&mut self, app: &App) {
        let hidden = app.window().is_minimized() || !app.window().is_visible();
        let guide = matches!(app.get_page().as_str(), "connect" | "locator");
        let desired = if hidden {
            [0; 2]
        } else if self.scene.is_some()
            && app.get_page().is_empty()
            && !app.global::<crate::ui::Controller3D>().get_photos()
        {
            [MASTER; 2]
        } else if guide {
            [app.get_guide_width().clamp(0, MASTER as i32) as u32, 0]
        } else {
            [app.get_front_width(), app.get_rear_width()].map(|w| (w.max(1) as u32).min(MASTER))
        };
        if hidden {
            if self.sides.iter().any(|s| s.current != 0) {
                if let Some(scene) = &self.scene {
                    scene.clear();
                }
                self.sides = Default::default();
                for i in 0..2 {
                    show(app, i, Image::default());
                }
                self.pending = [0; 2];
                self.sent = true;
                let _ = self.request.send(self.pending);
            }
            while self.ready.try_recv().is_ok() {}
            return;
        }
        for Ready {
            side,
            width,
            buffer,
        } in self.ready.try_iter()
        {
            if desired[side] != width {
                continue;
            }
            let image = Image::from_rgba8_premultiplied(buffer);
            self.sides[side].put(width, image.clone());
            self.sides[side].current = width;
            show(app, side, image);
        }
        let mut missing = [0; 2];
        for (i, &width) in desired.iter().enumerate() {
            if guide && i == 1 {
                continue;
            }
            if self.sides[i].current == 0 {
                self.preview(app, i);
            }
            if width < 128 || self.sides[i].current == width {
                continue;
            }
            if let Some(image) = self.sides[i].find(width) {
                show(app, i, image);
                self.sides[i].current = width;
            } else {
                missing[i] = width;
            }
        }
        if missing != self.pending {
            let needs_work = missing
                .iter()
                .enumerate()
                .any(|(i, w)| *w != 0 && *w != self.pending[i]);
            self.pending = missing;
            if needs_work || !self.sent {
                self.since = Instant::now();
                self.sent = false;
            }
        }
        if !self.sent && self.since.elapsed() >= Duration::from_millis(80) {
            if self.pending != [0; 2] {
                let _ = self.request.send(self.pending);
            }
            self.sent = true;
        }
    }
}

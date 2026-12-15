//! Render the same inert Steam setup scenes as the editor. No display, SDL,
//! controller session or Steam installation is needed. See qa/steam_video.py.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{self, Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, Rgb8Pixel, SharedPixelBuffer};
use std::{
    error::Error,
    io::{self, Write},
    rc::Rc,
};

slint::slint! {
    #[edition = "1.19"]
    import "../assets/fonts/Inter.ttf";
    import { SteamLesson, SteamMovie } from "../src/ui/steam-movie.slint";
    export component Film inherits Window {
        default-font-family: "Inter";
        default-font-size: 15px;
        in property <int> position;
        out property <int> length-ms: SteamLesson.length-ms;
        out property <int> step-ms: SteamLesson.step-ms;
        out property <string> caption: movie.caption;
        out property <string> heading: movie.heading;
        movie := SteamMovie { position-ms: root.position; }
    }
}

struct Studio(Rc<MinimalSoftwareWindow>);

impl Platform for Studio {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn time(ms: i32) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn main() -> Result<(), Box<dyn Error>> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    platform::set_platform(Box::new(Studio(window.clone())))?;
    let film = Film::new()?;
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let mut out = io::BufWriter::new(io::stdout().lock());
    if command == "captions" {
        writeln!(out, "WEBVTT\n")?;
        for ms in (0..film.get_length_ms()).step_by(film.get_step_ms() as usize) {
            film.set_position(ms);
            writeln!(
                out,
                "{} --> {}\n{}\n",
                time(ms),
                time(ms + film.get_step_ms()),
                film.get_caption()
            )?;
        }
        return Ok(out.flush()?);
    }
    let (width, height, fps) = match command.as_str() {
        "rgb" | "frames" => (
            args.next().ok_or("width required")?.parse::<u32>()?,
            args.next().ok_or("height required")?.parse::<u32>()?,
            args.next().ok_or("fps required")?.parse::<i32>()?,
        ),
        _ => return Err("Use captions or rgb WIDTH HEIGHT FPS or frames WIDTH HEIGHT FPS".into()),
    };
    if !(1..=60).contains(&fps) || !(320..=3840).contains(&width) || !(180..=2160).contains(&height)
    {
        return Err("Use 320..3840 x 180..2160 at 1..60 fps".into());
    }
    let frames = film.get_length_ms() * fps / 1000;
    if command == "frames" {
        writeln!(out, "{frames}")?;
        return Ok(out.flush()?);
    }
    window.set_size(PhysicalSize::new(width, height));
    film.show()?;
    let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
    for i in 0..frames {
        film.set_position(i * 1000 / fps);
        platform::update_timers_and_animations();
        window.draw_if_needed(|renderer| {
            renderer.render(pixels.make_mut_slice(), width as usize);
        });
        out.write_all(pixels.as_bytes())?;
    }
    out.flush()?;
    Ok(())
}

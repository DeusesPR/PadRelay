//! Follow the desktop's contrast theme and match the title bar to the window.
use super::{App, ContrastStyle, Highlight, Ink};
use slint::{
    Color, ComponentHandle,
    winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
};

#[repr(C)]
struct HighContrast {
    size: u32,
    flags: u32,
    scheme: *mut u16,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn SystemParametersInfoW(
        action: u32,
        param: u32,
        data: *mut std::ffi::c_void,
        flags: u32,
    ) -> i32;
    fn GetSysColor(index: i32) -> u32;
}

fn color(index: i32) -> Color {
    // SAFETY: this takes a numeric system color index and returns a COLORREF.
    let [r, g, b, _] = unsafe { GetSysColor(index) }.to_le_bytes();
    Color::from_rgb_u8(r, g, b)
}

fn luminance(c: Color) -> f32 {
    fn linear(v: u8) -> f32 {
        let x = v as f32 / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    }
    linear(c.red()) * 0.2126 + linear(c.green()) * 0.7152 + linear(c.blue()) * 0.0722
}

fn legible(c: Color, on: Color) -> bool {
    let (a, b) = (luminance(c), luminance(on));
    (a.max(b) + 0.05) >= 4.5 * (a.min(b) + 0.05)
}

fn colors(
    surface: Color,
    text: Color,
    highlight: Color,
    selected: Color,
    link: Color,
) -> ContrastStyle {
    // Highlight is also used for small labels on the window surface. Some
    // contrast themes intend it only as the background behind selected text.
    let (accent, on_accent) = if legible(highlight, surface) && legible(selected, highlight) {
        (highlight, selected)
    } else {
        (text, surface)
    };
    ContrastStyle {
        enabled: true,
        light: luminance(surface) > luminance(text),
        surface,
        text,
        accent,
        on_accent,
        link: if legible(link, surface) { link } else { text },
    }
}

fn preference() -> ContrastStyle {
    let mut request = HighContrast {
        size: size_of::<HighContrast>() as u32,
        flags: 0,
        scheme: std::ptr::null_mut(),
    };
    // SAFETY: SPI_GETHIGHCONTRAST fills the caller-owned HIGHCONTRASTW
    // structure. Only its HCF_HIGHCONTRASTON flag is needed.
    let ok = unsafe {
        SystemParametersInfoW(
            0x0042,
            request.size,
            std::ptr::from_mut(&mut request).cast(),
            0,
        )
    };
    if ok == 0 || request.flags & 1 == 0 {
        return ContrastStyle::default();
    }
    // COLOR_WINDOW, WINDOWTEXT, HIGHLIGHT, HIGHLIGHTTEXT and HOTLIGHT.
    colors(color(5), color(8), color(13), color(14), color(26))
}

fn update(app: &App) {
    app.global::<Ink>().set_system(preference());
    let mut animate: i32 = 0;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to this local.
    let ok =
        unsafe { SystemParametersInfoW(0x1042, 0, std::ptr::from_mut(&mut animate).cast(), 0) };
    app.global::<Highlight>()
        .set_desktop_reduces_motion(ok != 0 && animate == 0);
    title_bar(app);
}

/// Continue the top bar of the window, also while Windows itself is light. A
/// contrast theme keeps its own title bar.
pub(super) fn title_bar(app: &App) {
    use slint::winit_030::winit::{
        platform::windows::{Color, WindowExtWindows},
        window::Theme,
    };
    let ink = app.global::<Ink>();
    let c = ink.get_chrome();
    let (theme, color) = if ink.get_high() {
        (None, Color::SYSTEM_DEFAULT)
    } else {
        (
            Some(Theme::Dark),
            Color::from_rgb(c.red(), c.green(), c.blue()),
        )
    };
    app.window().with_winit_window(|w| {
        w.set_theme(theme);
        w.set_title_background_color(Some(color));
    });
}

pub(super) fn follow(app: &App) {
    update(app);
    let weak = app.as_weak();
    app.window().on_winit_window_event(move |_, event| {
        if let Some(app) = weak.upgrade() {
            match event {
                WindowEvent::Focused(true) | WindowEvent::ThemeChanged(_) => update(&app),
                WindowEvent::KeyboardInput { .. } => crate::editor::keep_focus(&app),
                _ => {}
            }
        }
        EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn honors_light_and_dark_contrast_themes() {
        let white = Color::from_rgb_u8(255, 255, 255);
        let black = Color::from_rgb_u8(0, 0, 0);
        let yellow = Color::from_rgb_u8(255, 255, 0);
        let blue = Color::from_rgb_u8(0, 0, 220);
        let dark = colors(black, white, yellow, black, blue);
        assert!(!dark.light && dark.enabled);
        assert_eq!(
            (dark.accent, dark.on_accent, dark.link),
            (yellow, black, white)
        );
        let light = colors(white, black, yellow, black, blue);
        assert!(light.light && light.enabled);
        assert_eq!(
            (light.accent, light.on_accent, light.link),
            (black, white, blue)
        );
        let selected = colors(white, black, blue, blue, blue);
        assert_eq!(selected.on_accent, white);
    }
}

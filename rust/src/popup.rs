//! Best-effort non-focus-stealing status popups for PadRelay.
//!
//! Displays compact dark action-set and low-battery overlays in a chosen screen
//! corner inside the active monitor's work area without stealing focus,
//! with clicks passing through to the game. Only a Test reminder explicitly
//! offering to resume accepts a click.
//!
//! - **Windows**: Native Win32 layered `WS_POPUP` window (`WS_EX_NOACTIVATE |
//!   WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW`)
//!   presented via `UpdateLayeredWindow` on a lazy blocking message thread
//!   (`GetMessageW`, zero idle CPU).
//! - **Linux (X11)**: Native X11 override-redirect window loaded dynamically
//!   via `libloading` (`libX11.so.6`, optional `libXrandr.so.2`,
//!   `libXfixes.so.3` click-through input shape, optional `libcairo.so.2` text
//!   rendering with a built-in software font fallback) on a lazy `poll()`-based
//!   worker thread (zero idle CPU).
//! - **Linux (Wayland)** and other platforms: Returns `false` from
//!   [`Popup::show`] so the caller can fall back to its native `tray.notify`.
//!
//! No `tick()` polling is required; expiration, coalescing, replacement, and
//! teardown are handled on the lazy background worker thread.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::work_area;

/// PadRelay dark palette (aligned with `src/ui/common.slint` `Ink`).
pub(crate) const COLOR_PANEL: [u8; 3] = [0x19, 0x1b, 0x22]; // #191b22
pub(crate) const COLOR_BORDER: [u8; 3] = [0x32, 0x35, 0x40]; // #323540
pub(crate) const COLOR_TEXT_MAIN: [u8; 3] = [0xf6, 0xf7, 0xfb]; // #f6f7fb
pub(crate) const COLOR_TEXT_MUTED: [u8; 3] = [0xb2, 0xb9, 0xca]; // #b2b9ca
pub(crate) const COLOR_MINT: [u8; 3] = [0x6c, 0xe7, 0xbf]; // #6ce7bf
pub(crate) const COLOR_CORAL: [u8; 3] = [0xff, 0x77, 0x67]; // #ff7767

pub(crate) const DEFAULT_SET_DURATION_MS: u32 = 2_000;
pub(crate) const DEFAULT_BATTERY_DURATION_MS: u32 = 4_000;
pub(crate) const MIN_DURATION_MS: u32 = 250;
pub(crate) const MAX_DURATION_MS: u32 = 30_000;

pub(crate) const BASE_MIN_WIDTH: i32 = 218;
pub(crate) const BASE_MAX_WIDTH: i32 = 336;
pub(crate) const BASE_HEIGHT: i32 = 64;
pub(crate) const BASE_RADIUS: i32 = 12;
pub(crate) const BASE_MARGIN: i32 = 20;
pub(crate) const BASE_STACK_GAP: i32 = 10;

const MAX_TEXT_CHARS: usize = 128;

/// Screen corner for popup placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Corner {
    TopRight = 0,
    TopLeft = 1,
    BottomRight = 2,
    BottomLeft = 3,
    Disabled = 4,
}

impl Corner {
    pub(crate) const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::TopRight,
            1 => Self::TopLeft,
            2 => Self::BottomRight,
            3 => Self::BottomLeft,
            _ => Self::Disabled,
        }
    }

    pub(crate) const fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    pub(crate) const fn is_bottom(self) -> bool {
        matches!(self, Self::BottomRight | Self::BottomLeft)
    }
}

/// Signed screen-space rectangle (`left..right`, `top..bottom`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub(crate) const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub(crate) const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    #[cfg(target_os = "linux")]
    pub(crate) const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn intersect(self, other: Self) -> Option<Self> {
        let r = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        if r.width() > 0 && r.height() > 0 {
            Some(r)
        } else {
            None
        }
    }
}

/// A soft pointer confined to the Test reminder. Games may hide or lock
/// the desktop cursor, so no controller event is injected into the OS.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pointer {
    #[default]
    Hidden,
    Point {
        x: u8,
        y: u8,
        down: bool,
    },
    Click,
}

impl Pointer {
    /// Keep a clean copy on first touch. Motion reuses the already rendered
    /// text and chrome and never changes window position or expiry.
    fn paint(self, bgra: &mut [u8], base: &mut Vec<u8>, width: i32, height: i32) {
        if base.is_empty() {
            base.extend_from_slice(bgra);
        } else {
            bgra.copy_from_slice(base);
        }
        let Self::Point { x, y, down } = self else {
            return;
        };
        let radius = (height / 10).max(3);
        let margin = radius * 2;
        let coord = |v, size| margin + i32::from(v) * (size - 2 * margin - 1) / 255;
        let (cx, cy) = (coord(x, width), coord(y, height));
        let outline = (radius / 3).max(1);
        for dy in -radius - outline..=radius + outline {
            for dx in -radius - outline..=radius + outline {
                let d = dx * dx + dy * dy;
                let color = if d > (radius + outline).pow(2) {
                    continue;
                } else if d > radius * radius {
                    COLOR_PANEL
                } else if down || d >= (radius - outline).pow(2) {
                    COLOR_MINT
                } else {
                    COLOR_TEXT_MAIN
                };
                let i = (((cy + dy) * width + cx + dx) * 4) as usize;
                bgra[i..i + 4].copy_from_slice(&[color[2], color[1], color[0], 255]);
            }
        }
    }
}

/// Sanitized popup request sent to the platform backend.
#[derive(Debug, Clone)]
pub(crate) struct PopupRequest {
    pub caption: String,
    pub primary: String,
    pub corner: Corner,
    pub duration_ms: u32,
    pub battery: bool,
    resume: Option<std::sync::mpsc::Sender<()>>,
}

/// Scales a 96-DPI logical pixel count to physical pixels for `dpi`.
pub(crate) fn scale_px(logical: i32, dpi: i32) -> i32 {
    let dpi = dpi.clamp(48, 768);
    (logical * dpi + 48) / 96
}

/// Normalizes a popup duration in milliseconds.
pub(crate) fn normalize_duration_ms(duration_ms: u32, battery: bool) -> u32 {
    if duration_ms == 0 {
        if battery {
            DEFAULT_BATTERY_DURATION_MS
        } else {
            DEFAULT_SET_DURATION_MS
        }
    } else {
        duration_ms.clamp(MIN_DURATION_MS, MAX_DURATION_MS)
    }
}

/// Collapses control characters and whitespace runs to single spaces and
/// bounds length so native text renderers never see embedded NULs or newlines.
pub(crate) fn sanitize_line(input: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    let mut count = 0usize;
    for ch in input.chars() {
        if ch == '\0' || ch.is_control() || ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if count >= MAX_TEXT_CHARS {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= MAX_TEXT_CHARS {
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

/// Builds a normalized [`PopupRequest`] from caller arguments, returning `None`
/// if both `title` and `message` are blank after sanitization.
pub(crate) fn build_request(
    title: &str,
    message: &str,
    corner: Corner,
    duration_ms: u32,
    battery: bool,
) -> Option<PopupRequest> {
    let clean_title = sanitize_line(title);
    let clean_message = sanitize_line(message);
    if clean_title.is_empty() && clean_message.is_empty() {
        return None;
    }
    let default_caption = if battery { "Low battery" } else { "PadRelay" };
    let (caption, primary) = match (clean_title.is_empty(), clean_message.is_empty()) {
        (false, false) => (clean_title, clean_message),
        (true, false) => (default_caption.to_string(), clean_message),
        (false, true) => (default_caption.to_string(), clean_title),
        (true, true) => unreachable!(),
    };
    Some(PopupRequest {
        caption,
        primary,
        corner,
        duration_ms: normalize_duration_ms(duration_ms, battery),
        battery,
        resume: None,
    })
}

/// Adjusts a monitor work area so a battery popup stacks in the second row
/// without overlapping an active action-set popup in either top or bottom
/// corners.
pub(crate) fn stack_work_area(
    mut work: Rect,
    card_height: i32,
    dpi: i32,
    corner: Corner,
    battery: bool,
) -> Rect {
    if !battery || corner == Corner::Disabled {
        return work;
    }
    let shift = card_height + scale_px(BASE_STACK_GAP, dpi);
    if work.height() >= card_height + shift {
        if corner.is_bottom() {
            work.bottom -= shift;
        } else {
            work.top += shift;
        }
    }
    work
}

/// Computes the final screen-space popup rectangle inside `work`, matching the
/// legacy PadRelay corner margins and clamping rules (including negative
/// multi-monitor coordinates).
pub(crate) fn compute_bounds(
    work: Rect,
    width: i32,
    height: i32,
    dpi: i32,
    corner: Corner,
) -> Rect {
    let margin = scale_px(BASE_MARGIN, dpi);
    let mut x = if corner.is_left() {
        work.left + margin
    } else {
        work.right - width - margin
    };
    let mut y = if corner.is_bottom() {
        work.bottom - height - margin
    } else {
        work.top + margin
    };
    let max_x = (work.right - width).max(work.left);
    let max_y = (work.bottom - height).max(work.top);
    x = x.clamp(work.left, max_x);
    y = y.clamp(work.top, max_y);
    Rect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

/// Computes the rounded-rectangle signed distance coverage in `0..=255` for
/// pixel `(x, y)` inside a `width x height` surface with corner radius `r`.
#[inline]
fn rounded_rect_coverage(x: i32, y: i32, width: i32, height: i32, radius: f32) -> u8 {
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let hw = width as f32 * 0.5;
    let hh = height as f32 * 0.5;
    let r = radius.min(hw).min(hh).max(0.0);
    let dx = (px - hw).abs() - (hw - r);
    let dy = (py - hh).abs() - (hh - r);
    let dist = if dx > 0.0 && dy > 0.0 {
        (dx * dx + dy * dy).sqrt() - r
    } else {
        dx.max(dy) - r
    };
    // Smooth 1px anti-aliased edge around dist == 0.
    let cov = (0.5 - dist).clamp(0.0, 1.0);
    (cov * 255.0 + 0.5) as u8
}

/// Paints the opaque card chrome (dark panel, 1px hairline border, rounded
/// left accent bar, and circular status indicator dot) into a top-down
/// little-endian BGRA buffer (`width * height * 4` bytes).
pub(crate) fn paint_card_chrome_bgra(
    buf: &mut [u8],
    width: i32,
    height: i32,
    dpi: i32,
    battery: bool,
) {
    if width <= 0 || height <= 0 {
        return;
    }
    let w = width as usize;
    let h = height as usize;
    if buf.len() < w * h * 4 {
        return;
    }

    let accent = if battery { COLOR_CORAL } else { COLOR_MINT };
    let radius = scale_px(BASE_RADIUS, dpi) as f32;
    let border_px = (scale_px(1, dpi)).max(1) as f32;

    // Left vertical accent pill.
    let bar_x0 = scale_px(10, dpi);
    let bar_w = scale_px(4, dpi).max(3);
    let bar_y0 = scale_px(12, dpi);
    let bar_y1 = (height - scale_px(12, dpi)).max(bar_y0 + 8);
    let bar_r = (bar_w as f32 * 0.5).max(1.5);

    // Small status dot on the caption row.
    let dot_r = (scale_px(4, dpi) as f32).max(3.0);
    let dot_cx = scale_px(28, dpi) as f32;
    let dot_cy = scale_px(20, dpi) as f32;

    for y in 0..height {
        for x in 0..width {
            let idx = (y as usize * w + x as usize) * 4;
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let hw = width as f32 * 0.5;
            let hh = height as f32 * 0.5;
            let r = radius.min(hw).min(hh).max(0.0);
            let dx = (px - hw).abs() - (hw - r);
            let dy = (py - hh).abs() - (hh - r);
            let dist = if dx > 0.0 && dy > 0.0 {
                (dx * dx + dy * dy).sqrt() - r
            } else {
                dx.max(dy) - r
            };

            // Subtle hairline border along the inner edge of the rounded rect.
            let border_mix = if dist > -border_px - 0.5 && dist < 0.5 {
                (dist + border_px + 0.5).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut rgb = lerp_rgb(COLOR_PANEL, COLOR_BORDER, border_mix);

            // Left accent pill.
            if x >= bar_x0 - 1 && x <= bar_x0 + bar_w + 1 && y >= bar_y0 - 1 && y <= bar_y1 + 1 {
                let cov =
                    rounded_rect_coverage(x - bar_x0, y - bar_y0, bar_w, bar_y1 - bar_y0, bar_r);
                if cov > 0 {
                    rgb = lerp_rgb(rgb, accent, cov as f32 / 255.0);
                }
            }

            // Status dot next to the caption.
            let ddx = px - dot_cx;
            let ddy = py - dot_cy;
            let ddist = (ddx * ddx + ddy * ddy).sqrt() - dot_r;
            if ddist < 0.75 {
                let cov = (0.5 - ddist).clamp(0.0, 1.0);
                rgb = lerp_rgb(rgb, accent, cov);
            }

            buf[idx] = rgb[2];
            buf[idx + 1] = rgb[1];
            buf[idx + 2] = rgb[0];
            buf[idx + 3] = 255;
        }
    }
}

/// Applies the anti-aliased rounded-rectangle alpha mask and premultiplies RGB
/// channels in place. Also restores `alpha = 255` for interior pixels where a
/// platform text renderer (such as Win32 GDI `DrawTextW`) may have cleared the
/// alpha byte.
pub(crate) fn apply_rounded_alpha_mask_bgra(buf: &mut [u8], width: i32, height: i32, dpi: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    let w = width as usize;
    let h = height as usize;
    if buf.len() < w * h * 4 {
        return;
    }
    let radius = scale_px(BASE_RADIUS, dpi) as f32;
    for y in 0..height {
        for x in 0..width {
            let idx = (y as usize * w + x as usize) * 4;
            let cov = rounded_rect_coverage(x, y, width, height, radius);
            if cov == 0 {
                buf[idx] = 0;
                buf[idx + 1] = 0;
                buf[idx + 2] = 0;
                buf[idx + 3] = 0;
            } else if cov == 255 {
                buf[idx + 3] = 255;
            } else {
                let a = u16::from(cov);
                buf[idx] = ((u16::from(buf[idx]) * a + 127) / 255) as u8;
                buf[idx + 1] = ((u16::from(buf[idx + 1]) * a + 127) / 255) as u8;
                buf[idx + 2] = ((u16::from(buf[idx + 2]) * a + 127) / 255) as u8;
                buf[idx + 3] = cov;
            }
        }
    }
}

#[inline]
fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t + 0.5) as u8,
        (a[1] as f32 * inv + b[1] as f32 * t + 0.5) as u8,
        (a[2] as f32 * inv + b[2] as f32 * t + 0.5) as u8,
    ]
}

/// Non-focus-stealing action-set and battery status popup controller.
///
/// Dropping `Popup` cleanly hides any visible overlay and joins its lazy
/// background worker thread (if one was started).
pub struct Popup {
    // Each reminder owns a separate one-shot reply. Dropping this end on
    // replacement or return to Edit also invalidates queued mouse events.
    resume: Option<std::sync::mpsc::Receiver<()>>,
    #[cfg(windows)]
    inner: windows::WindowsPopup,
    #[cfg(target_os = "linux")]
    inner: linux::LinuxPopup,
    #[cfg(not(any(windows, target_os = "linux")))]
    inner: UnsupportedPopup,
}

#[cfg(not(any(windows, target_os = "linux")))]
struct UnsupportedPopup;

impl Default for Popup {
    fn default() -> Self {
        Self::new()
    }
}

impl Popup {
    /// Creates a new popup controller without spawning any OS threads or
    /// windows until the first non-disabled [`Popup::show`] call.
    pub fn new() -> Self {
        Self {
            resume: None,
            #[cfg(windows)]
            inner: windows::WindowsPopup::new(),
            #[cfg(target_os = "linux")]
            inner: linux::LinuxPopup::new(),
            #[cfg(not(any(windows, target_os = "linux")))]
            inner: UnsupportedPopup,
        }
    }

    pub fn show_resume(&mut self, title: &str, body: &str, duration_ms: u32) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(mut req) = build_request(title, body, Corner::TopRight, duration_ms, false) {
            let (tx, rx) = std::sync::mpsc::channel();
            req.resume = Some(tx);
            if self.inner.show(req) {
                self.resume = Some(rx);
                return true;
            }
        }
        false
    }

    pub fn pointer(&self, pointer: Pointer) {
        #[cfg(any(windows, target_os = "linux"))]
        if self.resume.is_some() {
            self.inner.pointer(pointer);
        }
    }

    pub fn resume_clicked(&self) -> bool {
        self.resume.as_ref().is_some_and(|rx| rx.try_recv().is_ok())
    }

    pub fn cancel_resume(&mut self) {
        if self.resume.take().is_some() {
            #[cfg(any(windows, target_os = "linux"))]
            self.inner.hide_slot(false);
        }
    }

    /// Shows or replaces a non-focus-stealing status popup.
    ///
    /// - `corner`: `0` top-right, `1` top-left, `2` bottom-right,
    ///   `3` bottom-left, `4` disabled (hides any visible popup and returns
    ///   `true` so callers do not fall back to `tray.notify`).
    /// - `duration_ms`: display duration in milliseconds (`0` selects the
    ///   default: `2000ms` for action-set notices, `4000ms` for battery
    ///   warnings).
    /// - `battery`: `false` uses the mint active indicator (`#6ce7bf`);
    ///   `true` uses the coral battery accent (`#ff7767`) and an independent
    ///   stacked slot so rapid action-set switches do not overwrite low-battery
    ///   warnings.
    ///
    /// Returns `true` if shown/queued (or suppressed because `corner == 4`),
    /// or `false` if custom positioned popups are unsupported/unavailable on
    /// this session (for example, Wayland or headless Linux), signaling the
    /// caller to fall back to `tray.notify`.
    pub fn show(
        &mut self,
        title: &str,
        message: &str,
        corner: u8,
        duration_ms: u32,
        battery: bool,
    ) -> bool {
        let corner = Corner::from_u8(corner);
        if !battery || corner == Corner::Disabled {
            self.resume = None;
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            if corner == Corner::Disabled {
                self.inner.hide_all();
                return true;
            }
            let Some(req) = build_request(title, message, corner, duration_ms, battery) else {
                self.inner.hide_slot(battery);
                return true;
            };
            self.inner.show(req)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (title, message, duration_ms, battery);
            corner == Corner::Disabled
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_or_lifting_the_pointer_restores_the_card() {
        for dpi in [48, 96, 168, 768] {
            let (w, h) = (scale_px(BASE_MIN_WIDTH, dpi), scale_px(BASE_HEIGHT, dpi));
            let mut pixels = vec![0; (w * h * 4) as usize];
            paint_card_chrome_bgra(&mut pixels, w, h, dpi, false);
            let clean = pixels.clone();
            let mut base = Vec::new();
            for (x, y, down) in [(0, 0, false), (255, 255, true), (120, 75, false)] {
                Pointer::Point { x, y, down }.paint(&mut pixels, &mut base, w, h);
                assert!(pixels != clean && base == clean);
            }
            Pointer::Hidden.paint(&mut pixels, &mut base, w, h);
            assert!(pixels == clean);
        }
    }

    #[test]
    fn corner_mapping_and_placement_match_legacy_negative_coords() {
        let work = Rect {
            left: -3840,
            top: -2160,
            right: 0,
            bottom: -84,
        };
        let expected = [
            Rect {
                left: -476,
                top: -2120,
                right: -40,
                bottom: -1988,
            },
            Rect {
                left: -3800,
                top: -2120,
                right: -3364,
                bottom: -1988,
            },
            Rect {
                left: -476,
                top: -256,
                right: -40,
                bottom: -124,
            },
            Rect {
                left: -3800,
                top: -256,
                right: -3364,
                bottom: -124,
            },
        ];
        for (i, want) in expected.into_iter().enumerate() {
            let got = compute_bounds(work, 436, 132, 192, Corner::from_u8(i as u8));
            assert_eq!(got, want, "corner {i}");
        }
        assert_eq!(Corner::from_u8(4), Corner::Disabled);
        assert_eq!(Corner::from_u8(99), Corner::Disabled);
    }

    #[test]
    fn placement_clamps_safely_in_tiny_work_area() {
        let tiny = Rect {
            left: 100,
            top: 50,
            right: 200,
            bottom: 90,
        };
        for c in 0..4u8 {
            let r = compute_bounds(tiny, 300, 80, 96, Corner::from_u8(c));
            assert_eq!(r.left, 100);
            assert_eq!(r.top, 50);
            assert_eq!(r.width(), 300);
            assert_eq!(r.height(), 80);
        }
    }

    #[test]
    fn battery_stacks_without_overlapping_action_set_in_all_corners() {
        let work = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let h = scale_px(BASE_HEIGHT, 96);
        let w = 260;
        for c in 0..4u8 {
            let corner = Corner::from_u8(c);
            let set_rect = compute_bounds(work, w, h, 96, corner);
            let bat_work = stack_work_area(work, h, 96, corner, true);
            let bat_rect = compute_bounds(bat_work, w, h, 96, corner);
            assert!(
                set_rect.intersect(bat_rect).is_none(),
                "corner {c} overlapped: {set_rect:?} vs {bat_rect:?}"
            );
            assert!(bat_rect.left >= work.left && bat_rect.right <= work.right);
            assert!(bat_rect.top >= work.top && bat_rect.bottom <= work.bottom);
        }
    }

    #[test]
    fn sanitize_and_request_normalization() {
        assert_eq!(sanitize_line("  Driving\r\n\tSet\0  "), "Driving Set");
        assert!(build_request("   ", "\n\t", Corner::TopRight, 0, false).is_none());

        let r1 = build_request("Active", "Driving", Corner::TopRight, 0, false).unwrap();
        assert_eq!(r1.caption, "Active");
        assert_eq!(r1.primary, "Driving");
        assert_eq!(r1.duration_ms, DEFAULT_SET_DURATION_MS);

        let r2 = build_request("", "15% remaining", Corner::BottomLeft, 0, true).unwrap();
        assert_eq!(r2.caption, "Low battery");
        assert_eq!(r2.primary, "15% remaining");
        assert_eq!(r2.duration_ms, DEFAULT_BATTERY_DURATION_MS);

        let r3 = build_request("Driving", "", Corner::TopLeft, 10, false).unwrap();
        assert_eq!(r3.caption, "PadRelay");
        assert_eq!(r3.primary, "Driving");
        assert_eq!(r3.duration_ms, MIN_DURATION_MS);
    }

    #[test]
    fn card_chrome_and_rounded_alpha_mask_have_expected_colors_and_edges() {
        let w = 240;
        let h = scale_px(BASE_HEIGHT, 96);
        for battery in [false, true] {
            let mut buf = vec![0u8; (w * h * 4) as usize];
            paint_card_chrome_bgra(&mut buf, w, h, 96, battery);
            // Simulate GDI clearing alpha on interior text pixels.
            for y in 16..48 {
                for x in 40..200 {
                    buf[(y * w + x) as usize * 4 + 3] = 0;
                }
            }
            apply_rounded_alpha_mask_bgra(&mut buf, w, h, 96);

            // Outer corner must be fully transparent.
            assert_eq!(buf[3], 0);
            // Interior center must be fully opaque even after simulated GDI clear.
            let center = ((h / 2) * w + (w / 2)) as usize * 4;
            assert_eq!(buf[center + 3], 255);

            let mut smooth = 0usize;
            let mut accent_px = 0usize;
            let target = if battery { COLOR_CORAL } else { COLOR_MINT };
            for px in buf.as_chunks::<4>().0 {
                let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
                if a > 0 && a < 255 {
                    smooth += 1;
                }
                if a == 255 && r == target[0] && g == target[1] && b == target[2] {
                    accent_px += 1;
                }
            }
            assert!(smooth >= 12, "expected anti-aliased corner pixels");
            assert!(accent_px >= 60, "expected accent bar + dot pixels");
        }
    }

    #[test]
    fn disabled_corner_returns_true_without_spawning_worker() {
        let mut popup = Popup::new();
        assert!(popup.show("Active", "Driving", 4, 2000, false));
        assert!(popup.show("", "", 0, 2000, false));
    }
}

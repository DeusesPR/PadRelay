//! Native Linux X11 non-focus-stealing status popup (and Wayland fallback).
//!
//! - On **Wayland** sessions (`WAYLAND_DISPLAY` set or
//!   `XDG_SESSION_TYPE=wayland`), returns `false` from `show()` without
//!   spawning a thread so the caller falls back to its native `tray.notify`.
//! - On **X11** sessions, dynamically loads `libX11.so.6` (and optionally
//!   `libXrandr.so.2`, `libXfixes.so.3`, `libcairo.so.2`) via `libloading`
//!   and runs a lazy `poll()`-based worker thread (zero idle CPU when hidden).
//!   Windows are `override_redirect = True`, `WM_HINTS.input = False`,
//!   `_NET_WM_WINDOW_TYPE_NOTIFICATION`, and click-through via XFixes
//!   `ShapeInput` empty region except when offering to resume from Test.

use std::ffi::{
    CString, c_char, c_double, c_int, c_long, c_uchar, c_uint, c_ulong, c_ushort, c_void,
};
use std::mem::zeroed;
use std::ptr;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use libloading::Library;

use super::{
    BASE_HEIGHT, BASE_MAX_WIDTH, BASE_MIN_WIDTH, COLOR_CORAL, COLOR_PANEL, COLOR_TEXT_MAIN,
    COLOR_TEXT_MUTED, Pointer, PopupRequest, Rect, apply_rounded_alpha_mask_bgra, compute_bounds,
    paint_card_chrome_bgra, scale_px, stack_work_area,
};

type Display = c_void;
type Visual = c_void;
type Window = c_ulong;
type Colormap = c_ulong;
type Atom = c_ulong;
type Gc = *mut c_void;
type XserverRegion = c_ulong;

const CW_BACK_PIXEL: c_ulong = 1 << 1;
const CW_BORDER_PIXEL: c_ulong = 1 << 3;
const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 9;
const CW_SAVE_UNDER: c_ulong = 1 << 10;
const CW_EVENT_MASK: c_ulong = 1 << 11;
const CW_COLORMAP: c_ulong = 1 << 13;

const BUTTON_PRESS_MASK: c_long = 1 << 2;
const BUTTON_RELEASE_MASK: c_long = 1 << 3;
const BUTTON_PRESS: c_int = 4;
const BUTTON_RELEASE: c_int = 5;
const EXPOSURE_MASK: c_long = 1 << 15;
const INPUT_OUTPUT: c_uint = 1;
const TRUE_COLOR: c_int = 4;
const ALLOC_NONE: c_int = 0;
const Z_PIXMAP: c_int = 2;
const PROP_MODE_REPLACE: c_int = 0;
const XA_ATOM: Atom = 4;
const XA_CARDINAL: Atom = 6;
const XA_WINDOW: Atom = 33;
const INPUT_HINT: c_long = 1 << 0;
const EXPOSE_EVENT: c_int = 12;
const SHAPE_INPUT: c_int = 2;

const CAIRO_FORMAT_ARGB32: c_int = 0;
const CAIRO_FONT_SLANT_NORMAL: c_int = 0;
const CAIRO_FONT_WEIGHT_NORMAL: c_int = 0;
const CAIRO_FONT_WEIGHT_BOLD: c_int = 1;

#[repr(C)]
struct XSetWindowAttributes {
    background_pixmap: c_ulong,
    background_pixel: c_ulong,
    border_pixmap: c_ulong,
    border_pixel: c_ulong,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    colormap: Colormap,
    cursor: c_ulong,
}

#[repr(C)]
struct XVisualInfo {
    visual: *mut Visual,
    visualid: c_ulong,
    screen: c_int,
    depth: c_int,
    class: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    colormap_size: c_int,
    bits_per_rgb: c_int,
}

#[repr(C)]
struct XWmHints {
    flags: c_long,
    input: c_int,
    initial_state: c_int,
    icon_pixmap: c_ulong,
    icon_window: Window,
    icon_x: c_int,
    icon_y: c_int,
    icon_mask: c_ulong,
    window_group: c_ulong,
}

#[repr(C)]
struct XImageHeader {
    width: c_int,
    height: c_int,
    xoffset: c_int,
    format: c_int,
    data: *mut c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XExposeEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    window: Window,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    count: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct XButtonEvent {
    type_: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    button: c_uint,
    same_screen: c_int,
}

#[repr(C)]
union XEvent {
    type_: c_int,
    button: XButtonEvent,
    expose: XExposeEvent,
    pad: [c_long; 24],
}

#[repr(C)]
struct XrrScreenResources {
    timestamp: c_ulong,
    config_timestamp: c_ulong,
    ncrtc: c_int,
    crtcs: *mut c_ulong,
    noutput: c_int,
    outputs: *mut c_ulong,
    nmode: c_int,
    modes: *mut c_void,
}

#[repr(C)]
struct XrrCrtcInfo {
    timestamp: c_ulong,
    x: c_int,
    y: c_int,
    width: c_uint,
    height: c_uint,
    mode: c_ulong,
    noutput: c_int,
    outputs: *mut c_ulong,
    rotation: c_ushort,
    npossible: c_int,
    possible: *mut c_ulong,
    rotations: c_ushort,
}

#[repr(C)]
#[derive(Default)]
struct CairoTextExtents {
    x_bearing: c_double,
    y_bearing: c_double,
    width: c_double,
    height: c_double,
    x_advance: c_double,
    y_advance: c_double,
}

struct X11Api {
    _lib: Library,
    open_display: unsafe extern "C" fn(*const c_char) -> *mut Display,
    close_display: unsafe extern "C" fn(*mut Display) -> c_int,
    connection_number: unsafe extern "C" fn(*mut Display) -> c_int,
    default_screen: unsafe extern "C" fn(*mut Display) -> c_int,
    root_window: unsafe extern "C" fn(*mut Display, c_int) -> Window,
    display_width: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    display_height: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    default_visual: unsafe extern "C" fn(*mut Display, c_int) -> *mut Visual,
    default_depth: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    default_colormap: unsafe extern "C" fn(*mut Display, c_int) -> Colormap,
    match_visual_info:
        unsafe extern "C" fn(*mut Display, c_int, c_int, c_int, *mut XVisualInfo) -> c_int,
    create_colormap: unsafe extern "C" fn(*mut Display, Window, *mut Visual, c_int) -> Colormap,
    free_colormap: unsafe extern "C" fn(*mut Display, Colormap) -> c_int,
    create_window: unsafe extern "C" fn(
        *mut Display,
        Window,
        c_int,
        c_int,
        c_uint,
        c_uint,
        c_uint,
        c_int,
        c_uint,
        *mut Visual,
        c_ulong,
        *mut XSetWindowAttributes,
    ) -> Window,
    destroy_window: unsafe extern "C" fn(*mut Display, Window) -> c_int,
    map_raised: unsafe extern "C" fn(*mut Display, Window) -> c_int,
    unmap_window: unsafe extern "C" fn(*mut Display, Window) -> c_int,
    move_resize_window:
        unsafe extern "C" fn(*mut Display, Window, c_int, c_int, c_uint, c_uint) -> c_int,
    flush: unsafe extern "C" fn(*mut Display) -> c_int,
    pending: unsafe extern "C" fn(*mut Display) -> c_int,
    next_event: unsafe extern "C" fn(*mut Display, *mut XEvent) -> c_int,
    create_gc: unsafe extern "C" fn(*mut Display, Window, c_ulong, *mut c_void) -> Gc,
    free_gc: unsafe extern "C" fn(*mut Display, Gc) -> c_int,
    create_image: unsafe extern "C" fn(
        *mut Display,
        *mut Visual,
        c_uint,
        c_int,
        c_int,
        *mut c_char,
        c_uint,
        c_uint,
        c_int,
        c_int,
    ) -> *mut XImageHeader,
    put_image: unsafe extern "C" fn(
        *mut Display,
        Window,
        Gc,
        *mut XImageHeader,
        c_int,
        c_int,
        c_int,
        c_int,
        c_uint,
        c_uint,
    ) -> c_int,
    intern_atom: unsafe extern "C" fn(*mut Display, *const c_char, c_int) -> Atom,
    change_property: unsafe extern "C" fn(
        *mut Display,
        Window,
        Atom,
        Atom,
        c_int,
        c_int,
        *const c_uchar,
        c_int,
    ) -> c_int,
    get_window_property: unsafe extern "C" fn(
        *mut Display,
        Window,
        Atom,
        c_long,
        c_long,
        c_int,
        Atom,
        *mut Atom,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_uchar,
    ) -> c_int,
    free: unsafe extern "C" fn(*mut c_void) -> c_int,
    get_geometry: unsafe extern "C" fn(
        *mut Display,
        Window,
        *mut Window,
        *mut c_int,
        *mut c_int,
        *mut c_uint,
        *mut c_uint,
        *mut c_uint,
        *mut c_uint,
    ) -> c_int,
    translate_coordinates: unsafe extern "C" fn(
        *mut Display,
        Window,
        Window,
        c_int,
        c_int,
        *mut c_int,
        *mut c_int,
        *mut Window,
    ) -> c_int,
    query_pointer: unsafe extern "C" fn(
        *mut Display,
        Window,
        *mut Window,
        *mut Window,
        *mut c_int,
        *mut c_int,
        *mut c_int,
        *mut c_int,
        *mut c_uint,
    ) -> c_int,
    resource_manager_string: unsafe extern "C" fn(*mut Display) -> *const c_char,
    set_wm_hints: unsafe extern "C" fn(*mut Display, Window, *mut XWmHints) -> c_int,
}

impl X11Api {
    fn load() -> Option<Self> {
        let lib = unsafe {
            Library::new("libX11.so.6")
                .or_else(|_| Library::new("libX11.so"))
                .ok()?
        };
        macro_rules! sym {
            ($name:literal) => {
                unsafe { *lib.get($name).ok()? }
            };
        }
        Some(Self {
            open_display: sym!(b"XOpenDisplay\0"),
            close_display: sym!(b"XCloseDisplay\0"),
            connection_number: sym!(b"XConnectionNumber\0"),
            default_screen: sym!(b"XDefaultScreen\0"),
            root_window: sym!(b"XRootWindow\0"),
            display_width: sym!(b"XDisplayWidth\0"),
            display_height: sym!(b"XDisplayHeight\0"),
            default_visual: sym!(b"XDefaultVisual\0"),
            default_depth: sym!(b"XDefaultDepth\0"),
            default_colormap: sym!(b"XDefaultColormap\0"),
            match_visual_info: sym!(b"XMatchVisualInfo\0"),
            create_colormap: sym!(b"XCreateColormap\0"),
            free_colormap: sym!(b"XFreeColormap\0"),
            create_window: sym!(b"XCreateWindow\0"),
            destroy_window: sym!(b"XDestroyWindow\0"),
            map_raised: sym!(b"XMapRaised\0"),
            unmap_window: sym!(b"XUnmapWindow\0"),
            move_resize_window: sym!(b"XMoveResizeWindow\0"),
            flush: sym!(b"XFlush\0"),
            pending: sym!(b"XPending\0"),
            next_event: sym!(b"XNextEvent\0"),
            create_gc: sym!(b"XCreateGC\0"),
            free_gc: sym!(b"XFreeGC\0"),
            create_image: sym!(b"XCreateImage\0"),
            put_image: sym!(b"XPutImage\0"),
            intern_atom: sym!(b"XInternAtom\0"),
            change_property: sym!(b"XChangeProperty\0"),
            get_window_property: sym!(b"XGetWindowProperty\0"),
            free: sym!(b"XFree\0"),
            get_geometry: sym!(b"XGetGeometry\0"),
            translate_coordinates: sym!(b"XTranslateCoordinates\0"),
            query_pointer: sym!(b"XQueryPointer\0"),
            resource_manager_string: sym!(b"XResourceManagerString\0"),
            set_wm_hints: sym!(b"XSetWMHints\0"),
            _lib: lib,
        })
    }
}

struct XrandrApi {
    _lib: Library,
    get_screen_resources_current:
        unsafe extern "C" fn(*mut Display, Window) -> *mut XrrScreenResources,
    free_screen_resources: unsafe extern "C" fn(*mut XrrScreenResources),
    get_crtc_info:
        unsafe extern "C" fn(*mut Display, *mut XrrScreenResources, c_ulong) -> *mut XrrCrtcInfo,
    free_crtc_info: unsafe extern "C" fn(*mut XrrCrtcInfo),
}

impl XrandrApi {
    fn load() -> Option<Self> {
        let lib = unsafe {
            Library::new("libXrandr.so.2")
                .or_else(|_| Library::new("libXrandr.so"))
                .ok()?
        };
        macro_rules! sym {
            ($name:literal) => {
                unsafe { *lib.get($name).ok()? }
            };
        }
        Some(Self {
            get_screen_resources_current: sym!(b"XRRGetScreenResourcesCurrent\0"),
            free_screen_resources: sym!(b"XRRFreeScreenResources\0"),
            get_crtc_info: sym!(b"XRRGetCrtcInfo\0"),
            free_crtc_info: sym!(b"XRRFreeCrtcInfo\0"),
            _lib: lib,
        })
    }
}

struct XfixesApi {
    _lib: Library,
    create_region: unsafe extern "C" fn(*mut Display, *const c_void, c_int) -> XserverRegion,
    set_window_shape_region:
        unsafe extern "C" fn(*mut Display, Window, c_int, c_int, c_int, XserverRegion),
    destroy_region: unsafe extern "C" fn(*mut Display, XserverRegion),
}

impl XfixesApi {
    fn load() -> Option<Self> {
        let lib = unsafe {
            Library::new("libXfixes.so.3")
                .or_else(|_| Library::new("libXfixes.so"))
                .ok()?
        };
        macro_rules! sym {
            ($name:literal) => {
                unsafe { *lib.get($name).ok()? }
            };
        }
        Some(Self {
            create_region: sym!(b"XFixesCreateRegion\0"),
            set_window_shape_region: sym!(b"XFixesSetWindowShapeRegion\0"),
            destroy_region: sym!(b"XFixesDestroyRegion\0"),
            _lib: lib,
        })
    }
}

struct CairoApi {
    _lib: Library,
    image_surface_create_for_data:
        unsafe extern "C" fn(*mut c_uchar, c_int, c_int, c_int, c_int) -> *mut c_void,
    surface_flush: unsafe extern "C" fn(*mut c_void),
    surface_destroy: unsafe extern "C" fn(*mut c_void),
    create: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void),
    select_font_face: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int),
    set_font_size: unsafe extern "C" fn(*mut c_void, c_double),
    set_source_rgb: unsafe extern "C" fn(*mut c_void, c_double, c_double, c_double),
    text_extents: unsafe extern "C" fn(*mut c_void, *const c_char, *mut CairoTextExtents),
    move_to: unsafe extern "C" fn(*mut c_void, c_double, c_double),
    show_text: unsafe extern "C" fn(*mut c_void, *const c_char),
    save: unsafe extern "C" fn(*mut c_void),
    restore: unsafe extern "C" fn(*mut c_void),
    rectangle: unsafe extern "C" fn(*mut c_void, c_double, c_double, c_double, c_double),
    clip: unsafe extern "C" fn(*mut c_void),
}

impl CairoApi {
    fn load() -> Option<Self> {
        let lib = unsafe {
            Library::new("libcairo.so.2")
                .or_else(|_| Library::new("libcairo.so"))
                .ok()?
        };
        macro_rules! sym {
            ($name:literal) => {
                unsafe { *lib.get($name).ok()? }
            };
        }
        Some(Self {
            image_surface_create_for_data: sym!(b"cairo_image_surface_create_for_data\0"),
            surface_flush: sym!(b"cairo_surface_flush\0"),
            surface_destroy: sym!(b"cairo_surface_destroy\0"),
            create: sym!(b"cairo_create\0"),
            destroy: sym!(b"cairo_destroy\0"),
            select_font_face: sym!(b"cairo_select_font_face\0"),
            set_font_size: sym!(b"cairo_set_font_size\0"),
            set_source_rgb: sym!(b"cairo_set_source_rgb\0"),
            text_extents: sym!(b"cairo_text_extents\0"),
            move_to: sym!(b"cairo_move_to\0"),
            show_text: sym!(b"cairo_show_text\0"),
            save: sym!(b"cairo_save\0"),
            restore: sym!(b"cairo_restore\0"),
            rectangle: sym!(b"cairo_rectangle\0"),
            clip: sym!(b"cairo_clip\0"),
            _lib: lib,
        })
    }
}

/// Returns `true` when running under a Wayland session where custom global
/// corner placement is unavailable and the caller should fall back to
/// `tray.notify`.
fn is_wayland_env(wayland_display: Option<&str>, session_type: Option<&str>) -> bool {
    if let Some(wd) = wayland_display
        && !wd.trim().is_empty()
    {
        return true;
    }
    if let Some(st) = session_type
        && st.trim().eq_ignore_ascii_case("wayland")
    {
        return true;
    }
    false
}

fn is_x11_available_env(
    wayland_display: Option<&str>,
    session_type: Option<&str>,
    x11_display: Option<&str>,
) -> bool {
    if is_wayland_env(wayland_display, session_type) {
        return false;
    }
    x11_display.is_some_and(|d| !d.trim().is_empty())
}

fn is_x11_session() -> bool {
    let wd = std::env::var("WAYLAND_DISPLAY").ok();
    let st = std::env::var("XDG_SESSION_TYPE").ok();
    let dpy = std::env::var("DISPLAY").ok();
    is_x11_available_env(wd.as_deref(), st.as_deref(), dpy.as_deref())
}

/// Parses `Xft.dpi:` from an X11 resource manager string.
fn parse_xft_dpi(resources: &str) -> Option<i32> {
    for line in resources.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Xft.dpi:")
            && let Ok(val) = rest.trim().parse::<f32>()
        {
            let dpi = val.round() as i32;
            if (48..=768).contains(&dpi) {
                return Some(dpi);
            }
        }
    }
    None
}

/// Renders a popup card into a top-down premultiplied BGRA buffer using
/// `libcairo.so.2` when available, falling back to a clean built-in 5x7
/// bitmap font when Cairo is absent.
struct RenderedCard {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

fn render_card_linux(
    req: &PopupRequest,
    dpi: i32,
    argb_alpha: bool,
    cairo: Option<&CairoApi>,
) -> RenderedCard {
    let dpi = dpi.clamp(48, 768);
    let height = scale_px(BASE_HEIGHT, dpi).max(24);
    let min_w = scale_px(BASE_MIN_WIDTH, dpi);
    let max_w = scale_px(BASE_MAX_WIDTH, dpi).max(min_w);

    if let Some(c) = cairo
        && let Some(card) = render_card_cairo(c, req, dpi, min_w, max_w, height, argb_alpha)
    {
        return card;
    }
    render_card_fallback_font(req, dpi, min_w, max_w, height, argb_alpha)
}

fn render_card_cairo(
    c: &CairoApi,
    req: &PopupRequest,
    dpi: i32,
    min_w: i32,
    max_w: i32,
    height: i32,
    argb_alpha: bool,
) -> Option<RenderedCard> {
    let cap_cstr = CString::new(req.caption.as_str()).ok()?;
    let pri_cstr = CString::new(req.primary.as_str()).ok()?;
    let font_family = c"Sans".as_ptr();

    let cap_size = (12.5 * dpi as f64 / 96.0).max(9.0);
    let pri_size = (16.5 * dpi as f64 / 96.0).max(11.0);

    // Measure text widths using a tiny 1x1 scratch surface.
    let mut scratch = [0u8; 4];
    let measure_surf = unsafe {
        (c.image_surface_create_for_data)(scratch.as_mut_ptr(), CAIRO_FORMAT_ARGB32, 1, 1, 4)
    };
    if measure_surf.is_null() {
        return None;
    }
    let measure_cr = unsafe { (c.create)(measure_surf) };
    let (cap_w, pri_w) = if !measure_cr.is_null() {
        let mut cap_ext = CairoTextExtents::default();
        let mut pri_ext = CairoTextExtents::default();
        unsafe {
            (c.select_font_face)(
                measure_cr,
                font_family,
                CAIRO_FONT_SLANT_NORMAL,
                CAIRO_FONT_WEIGHT_BOLD,
            );
            (c.set_font_size)(measure_cr, cap_size);
            (c.text_extents)(measure_cr, cap_cstr.as_ptr(), &mut cap_ext);

            (c.select_font_face)(
                measure_cr,
                font_family,
                CAIRO_FONT_SLANT_NORMAL,
                CAIRO_FONT_WEIGHT_BOLD,
            );
            (c.set_font_size)(measure_cr, pri_size);
            (c.text_extents)(measure_cr, pri_cstr.as_ptr(), &mut pri_ext);
            (c.destroy)(measure_cr);
        }
        (
            cap_ext.x_advance.max(cap_ext.width).ceil() as i32,
            pri_ext.x_advance.max(pri_ext.width).ceil() as i32,
        )
    } else {
        (0, 0)
    };
    unsafe {
        (c.surface_destroy)(measure_surf);
    }

    let text_left = scale_px(24, dpi);
    let caption_left = scale_px(38, dpi);
    let right_pad = scale_px(18, dpi);
    let needed_w = (caption_left + cap_w + right_pad).max(text_left + pri_w + right_pad);
    let width = needed_w.clamp(min_w, max_w);

    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    paint_card_chrome_bgra(&mut pixels, width, height, dpi, req.battery);

    let surf = unsafe {
        (c.image_surface_create_for_data)(
            pixels.as_mut_ptr(),
            CAIRO_FORMAT_ARGB32,
            width,
            height,
            width * 4,
        )
    };
    if surf.is_null() {
        return None;
    }
    let cr = unsafe { (c.create)(surf) };
    if !cr.is_null() {
        let clip_right = (width - scale_px(14, dpi)).max(caption_left + 1) as f64;
        let cap_rgb = if req.battery {
            COLOR_CORAL
        } else {
            COLOR_TEXT_MUTED
        };
        unsafe {
            (c.save)(cr);
            (c.rectangle)(
                cr,
                caption_left as f64,
                0.0,
                (clip_right - caption_left as f64).max(1.0),
                height as f64,
            );
            (c.clip)(cr);
            (c.select_font_face)(
                cr,
                font_family,
                CAIRO_FONT_SLANT_NORMAL,
                CAIRO_FONT_WEIGHT_BOLD,
            );
            (c.set_font_size)(cr, cap_size);
            (c.set_source_rgb)(
                cr,
                cap_rgb[0] as f64 / 255.0,
                cap_rgb[1] as f64 / 255.0,
                cap_rgb[2] as f64 / 255.0,
            );
            (c.move_to)(cr, caption_left as f64, scale_px(24, dpi) as f64);
            (c.show_text)(cr, cap_cstr.as_ptr());
            (c.restore)(cr);

            (c.save)(cr);
            (c.rectangle)(
                cr,
                text_left as f64,
                0.0,
                (clip_right - text_left as f64).max(1.0),
                height as f64,
            );
            (c.clip)(cr);
            (c.select_font_face)(
                cr,
                font_family,
                CAIRO_FONT_SLANT_NORMAL,
                CAIRO_FONT_WEIGHT_NORMAL,
            );
            (c.set_font_size)(cr, pri_size);
            (c.set_source_rgb)(
                cr,
                COLOR_TEXT_MAIN[0] as f64 / 255.0,
                COLOR_TEXT_MAIN[1] as f64 / 255.0,
                COLOR_TEXT_MAIN[2] as f64 / 255.0,
            );
            (c.move_to)(cr, text_left as f64, scale_px(48, dpi) as f64);
            (c.show_text)(cr, pri_cstr.as_ptr());
            (c.restore)(cr);

            (c.destroy)(cr);
            (c.surface_flush)(surf);
        }
    }
    unsafe {
        (c.surface_destroy)(surf);
    }

    if argb_alpha {
        apply_rounded_alpha_mask_bgra(&mut pixels, width, height, dpi);
    } else {
        flatten_opaque_bgra(&mut pixels, COLOR_PANEL);
    }
    Some(RenderedCard {
        width,
        height,
        pixels,
    })
}

/// Compact 5x7 ASCII bitmap font fallback for X11 systems without `libcairo`.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x13, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
        '-' | '—' | '–' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        '.' | '·' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x04],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        ' ' => [0x00; 7],
        _ => [0x0E, 0x11, 0x02, 0x04, 0x04, 0x00, 0x04],
    }
}

fn draw_bitmap_text(
    buf: &mut [u8],
    [width, height]: [i32; 2],
    [x0, y0]: [i32; 2],
    max_x: i32,
    scale: i32,
    rgb: [u8; 3],
    text: &str,
) {
    let scale = scale.max(1);
    let advance = 6 * scale;
    let mut cx = x0;
    for ch in text.chars() {
        if cx + 5 * scale > max_x {
            break;
        }
        let rows = glyph_5x7(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cx + rx * scale + sx;
                            let py = y0 + (ry as i32) * scale + sy;
                            if px >= 0 && px < width && py >= 0 && py < height {
                                let idx = (py as usize * width as usize + px as usize) * 4;
                                buf[idx] = rgb[2];
                                buf[idx + 1] = rgb[1];
                                buf[idx + 2] = rgb[0];
                                buf[idx + 3] = 255;
                            }
                        }
                    }
                }
            }
        }
        cx += advance;
    }
}

fn render_card_fallback_font(
    req: &PopupRequest,
    dpi: i32,
    min_w: i32,
    max_w: i32,
    height: i32,
    argb_alpha: bool,
) -> RenderedCard {
    let cap_scale = ((dpi + 48) / 96).max(1);
    let pri_scale = ((2 * dpi + 48) / 96).max(2);
    let text_left = scale_px(24, dpi);
    let caption_left = scale_px(38, dpi);
    let right_pad = scale_px(18, dpi);

    let cap_w = req.caption.chars().count() as i32 * 6 * cap_scale;
    let pri_w = req.primary.chars().count() as i32 * 6 * pri_scale;
    let width = (caption_left + cap_w + right_pad)
        .max(text_left + pri_w + right_pad)
        .clamp(min_w, max_w);

    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    paint_card_chrome_bgra(&mut pixels, width, height, dpi, req.battery);

    let max_x = (width - scale_px(14, dpi)).max(caption_left + 1);
    let cap_rgb = if req.battery {
        COLOR_CORAL
    } else {
        COLOR_TEXT_MUTED
    };
    draw_bitmap_text(
        &mut pixels,
        [width, height],
        [caption_left, scale_px(16, dpi)],
        max_x,
        cap_scale,
        cap_rgb,
        &req.caption,
    );
    draw_bitmap_text(
        &mut pixels,
        [width, height],
        [text_left, scale_px(34, dpi)],
        max_x,
        pri_scale,
        COLOR_TEXT_MAIN,
        &req.primary,
    );

    if argb_alpha {
        apply_rounded_alpha_mask_bgra(&mut pixels, width, height, dpi);
    } else {
        flatten_opaque_bgra(&mut pixels, COLOR_PANEL);
    }
    RenderedCard {
        width,
        height,
        pixels,
    }
}

fn flatten_opaque_bgra(pixels: &mut [u8], bg: [u8; 3]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        if px[3] == 0 {
            px[0] = bg[2];
            px[1] = bg[1];
            px[2] = bg[0];
        }
        px[3] = 255;
    }
}

struct X11SlotWindow {
    win: Window,
    gc: Gc,
    mapped: bool,
    expires_at: Option<Instant>,
    card: Option<RenderedCard>,
}

struct X11Backend {
    x11: X11Api,
    xrandr: Option<XrandrApi>,
    xfixes: Option<XfixesApi>,
    cairo: Option<CairoApi>,
    dpy: *mut Display,
    screen: c_int,
    root: Window,
    visual: *mut Visual,
    depth: c_int,
    colormap: Colormap,
    owns_colormap: bool,
    argb_alpha: bool,
    action: X11SlotWindow,
    base: Vec<u8>,
    resume: Option<mpsc::Sender<()>>,
    pressed: bool,
    battery: Option<X11SlotWindow>,
}

impl X11Backend {
    fn open() -> Option<Self> {
        let x11 = X11Api::load()?;
        let dpy = unsafe { (x11.open_display)(ptr::null()) };
        if dpy.is_null() {
            return None;
        }
        let screen = unsafe { (x11.default_screen)(dpy) };
        let root = unsafe { (x11.root_window)(dpy, screen) };

        let mut vinfo: XVisualInfo = unsafe { zeroed() };
        let (visual, depth, colormap, owns_colormap, argb_alpha) =
            if unsafe { (x11.match_visual_info)(dpy, screen, 32, TRUE_COLOR, &mut vinfo) } != 0
                && !vinfo.visual.is_null()
            {
                let cmap = unsafe { (x11.create_colormap)(dpy, root, vinfo.visual, ALLOC_NONE) };
                (vinfo.visual, 32, cmap, true, true)
            } else {
                let vis = unsafe { (x11.default_visual)(dpy, screen) };
                let dep = unsafe { (x11.default_depth)(dpy, screen) };
                let cmap = unsafe { (x11.default_colormap)(dpy, screen) };
                (vis, dep, cmap, false, false)
            };

        let xrandr = XrandrApi::load();
        let xfixes = XfixesApi::load();
        let cairo = CairoApi::load();

        let action = create_slot_window(&x11, xfixes.as_ref(), dpy, root, visual, depth, colormap)?;

        Some(Self {
            x11,
            xrandr,
            xfixes,
            cairo,
            dpy,
            screen,
            root,
            visual,
            depth,
            colormap,
            owns_colormap,
            argb_alpha,
            action,
            base: Vec::new(),
            resume: None,
            pressed: false,
            battery: None,
        })
    }

    fn connection_fd(&self) -> c_int {
        unsafe { (self.x11.connection_number)(self.dpy) }
    }

    fn dpi(&self) -> i32 {
        let ptr = unsafe { (self.x11.resource_manager_string)(self.dpy) };
        if ptr.is_null() {
            return 96;
        }
        let cstr = unsafe { std::ffi::CStr::from_ptr(ptr) };
        cstr.to_str().ok().and_then(parse_xft_dpi).unwrap_or(96)
    }

    fn root_rect(&self) -> Rect {
        let w = unsafe { (self.x11.display_width)(self.dpy, self.screen) }.max(1);
        let h = unsafe { (self.x11.display_height)(self.dpy, self.screen) }.max(1);
        Rect {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        }
    }

    fn query_net_workarea(&self) -> Option<Rect> {
        let atom = intern(&self.x11, self.dpy, b"_NET_WORKAREA\0");
        if atom == 0 {
            return None;
        }
        let mut actual_type: Atom = 0;
        let mut actual_format: c_int = 0;
        let mut nitems: c_ulong = 0;
        let mut bytes_after: c_ulong = 0;
        let mut prop: *mut c_uchar = ptr::null_mut();
        let rc = unsafe {
            (self.x11.get_window_property)(
                self.dpy,
                self.root,
                atom,
                0,
                4,
                0,
                XA_CARDINAL,
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut prop,
            )
        };
        if rc != 0 || prop.is_null() {
            return None;
        }
        let rect = if actual_format == 32 && nitems >= 4 {
            let vals = unsafe { std::slice::from_raw_parts(prop.cast::<c_long>(), 4) };
            let x = vals[0] as i32;
            let y = vals[1] as i32;
            let w = vals[2] as i32;
            let h = vals[3] as i32;
            if w > 0 && h > 0 {
                Some(Rect {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                })
            } else {
                None
            }
        } else {
            None
        };
        unsafe {
            (self.x11.free)(prop.cast());
        }
        rect
    }

    fn active_focus_point(&self) -> Option<(i32, i32)> {
        let atom = intern(&self.x11, self.dpy, b"_NET_ACTIVE_WINDOW\0");
        if atom != 0 {
            let mut actual_type: Atom = 0;
            let mut actual_format: c_int = 0;
            let mut nitems: c_ulong = 0;
            let mut bytes_after: c_ulong = 0;
            let mut prop: *mut c_uchar = ptr::null_mut();
            let rc = unsafe {
                (self.x11.get_window_property)(
                    self.dpy,
                    self.root,
                    atom,
                    0,
                    1,
                    0,
                    XA_WINDOW,
                    &mut actual_type,
                    &mut actual_format,
                    &mut nitems,
                    &mut bytes_after,
                    &mut prop,
                )
            };
            if rc == 0 && !prop.is_null() {
                let active_win = if actual_format == 32 && nitems >= 1 {
                    unsafe { *prop.cast::<c_ulong>() }
                } else {
                    0
                };
                unsafe {
                    (self.x11.free)(prop.cast());
                }
                if active_win != 0 && active_win != self.root {
                    let mut geom_root: Window = 0;
                    let (mut x, mut y) = (0, 0);
                    let (mut w, mut h, mut bw, mut dep) = (0, 0, 0, 0);
                    if unsafe {
                        (self.x11.get_geometry)(
                            self.dpy,
                            active_win,
                            &mut geom_root,
                            &mut x,
                            &mut y,
                            &mut w,
                            &mut h,
                            &mut bw,
                            &mut dep,
                        )
                    } != 0
                    {
                        let (mut rx, mut ry) = (0, 0);
                        let mut child: Window = 0;
                        if unsafe {
                            (self.x11.translate_coordinates)(
                                self.dpy,
                                active_win,
                                self.root,
                                (w / 2) as c_int,
                                (h / 2) as c_int,
                                &mut rx,
                                &mut ry,
                                &mut child,
                            )
                        } != 0
                        {
                            return Some((rx, ry));
                        }
                    }
                }
            }
        }

        // Fallback to pointer location.
        let (mut root_ret, mut child_ret) = (0, 0);
        let (mut rx, mut ry, mut wx, mut wy) = (0, 0, 0, 0);
        let mut mask: c_uint = 0;
        if unsafe {
            (self.x11.query_pointer)(
                self.dpy,
                self.root,
                &mut root_ret,
                &mut child_ret,
                &mut rx,
                &mut ry,
                &mut wx,
                &mut wy,
                &mut mask,
            )
        } != 0
        {
            return Some((rx, ry));
        }
        None
    }

    fn active_work_area(&self) -> Rect {
        let root_rect = self.root_rect();
        let net_work = self.query_net_workarea();
        let focus_pt = self.active_focus_point();

        if let Some(rr) = &self.xrandr {
            let res = unsafe { (rr.get_screen_resources_current)(self.dpy, self.root) };
            if !res.is_null() {
                let mut monitors = Vec::new();
                let ncrtc = unsafe { (*res).ncrtc }.max(0) as usize;
                let crtcs = unsafe { (*res).crtcs };
                if !crtcs.is_null() {
                    for i in 0..ncrtc {
                        let crtc_id = unsafe { *crtcs.add(i) };
                        let info = unsafe { (rr.get_crtc_info)(self.dpy, res, crtc_id) };
                        if !info.is_null() {
                            let (x, y, w, h, mode) = unsafe {
                                (
                                    (*info).x,
                                    (*info).y,
                                    (*info).width as i32,
                                    (*info).height as i32,
                                    (*info).mode,
                                )
                            };
                            unsafe {
                                (rr.free_crtc_info)(info);
                            }
                            if mode != 0 && w > 0 && h > 0 {
                                monitors.push(Rect {
                                    left: x,
                                    top: y,
                                    right: x + w,
                                    bottom: y + h,
                                });
                            }
                        }
                    }
                }
                unsafe {
                    (rr.free_screen_resources)(res);
                }

                if let Some(mon) = pick_monitor(&monitors, focus_pt) {
                    if let Some(work) = net_work
                        && let Some(clipped) = mon.intersect(work)
                    {
                        return clipped;
                    }
                    return mon;
                }
            }
        }

        net_work.unwrap_or(root_rect)
    }

    fn show_slot(&mut self, req: &PopupRequest) {
        let dpi = self.dpi();
        let work = self.active_work_area();
        let card = render_card_linux(req, dpi, self.argb_alpha, self.cairo.as_ref());
        let stacked = stack_work_area(work, card.height, dpi, req.corner, req.battery);
        let bounds = compute_bounds(stacked, card.width, card.height, dpi, req.corner);
        let deadline = Instant::now() + Duration::from_millis(u64::from(req.duration_ms));

        if req.battery && self.battery.is_none() {
            self.battery = create_slot_window(
                &self.x11,
                self.xfixes.as_ref(),
                self.dpy,
                self.root,
                self.visual,
                self.depth,
                self.colormap,
            );
        }

        let slot = if req.battery {
            match self.battery.as_mut() {
                Some(s) => s,
                None => return,
            }
        } else {
            if self.resume.is_some() != req.resume.is_some() {
                set_input_shape(
                    self.xfixes.as_ref(),
                    self.dpy,
                    self.action.win,
                    req.resume.is_some(),
                );
            }
            self.base.clear();
            self.resume = req.resume.clone();
            self.pressed = false;
            &mut self.action
        };

        unsafe {
            (self.x11.move_resize_window)(
                self.dpy,
                slot.win,
                bounds.left,
                bounds.top,
                card.width as c_uint,
                card.height as c_uint,
            );
            if !slot.mapped {
                (self.x11.map_raised)(self.dpy, slot.win);
                slot.mapped = true;
            }
        }
        slot.expires_at = Some(deadline);
        slot.card = Some(card);
        blit_slot(&self.x11, self.dpy, self.visual, self.depth, slot);
        unsafe {
            (self.x11.flush)(self.dpy);
        }
    }

    fn pointer(&mut self, pointer: Pointer) {
        let Some(tx) = &self.resume else { return };
        if !self.action.mapped || self.action.expires_at.is_none_or(|at| Instant::now() >= at) {
            return;
        }
        if pointer == Pointer::Click {
            let _ = tx.send(());
            self.hide_slot(false);
        } else if let Some(card) = self.action.card.as_mut() {
            pointer.paint(&mut card.pixels, &mut self.base, card.width, card.height);
            blit_slot(&self.x11, self.dpy, self.visual, self.depth, &self.action);
            unsafe { (self.x11.flush)(self.dpy) };
        }
    }

    fn hide_slot(&mut self, battery: bool) {
        let slot = if battery {
            self.battery.as_mut()
        } else {
            Some(&mut self.action)
        };
        if let Some(s) = slot {
            unmap_slot(&self.x11, self.dpy, s);
            unsafe {
                (self.x11.flush)(self.dpy);
            }
        }
    }

    fn expire_due(&mut self, now: Instant) {
        let mut flushed = false;
        if let Some(exp) = self.action.expires_at
            && now >= exp
        {
            unmap_slot(&self.x11, self.dpy, &mut self.action);
            flushed = true;
        }
        if let Some(bat) = self.battery.as_mut()
            && let Some(exp) = bat.expires_at
            && now >= exp
        {
            unmap_slot(&self.x11, self.dpy, bat);
            flushed = true;
        }
        if flushed {
            unsafe {
                (self.x11.flush)(self.dpy);
            }
        }
    }

    fn next_timeout_ms(&self, now: Instant) -> c_int {
        let mut earliest: Option<Instant> = self.action.expires_at;
        if let Some(bat) = &self.battery
            && let Some(exp) = bat.expires_at
        {
            earliest = Some(match earliest {
                Some(cur) => cur.min(exp),
                None => exp,
            });
        }
        match earliest {
            None => -1,
            Some(exp) => {
                if exp <= now {
                    0
                } else {
                    let ms = exp.saturating_duration_since(now).as_millis();
                    ms.min(c_int::MAX as u128) as c_int
                }
            }
        }
    }

    fn drain_x11_events(&mut self) {
        let mut ev: XEvent = unsafe { zeroed() };
        while unsafe { (self.x11.pending)(self.dpy) } > 0 {
            unsafe {
                (self.x11.next_event)(self.dpy, &mut ev);
            }
            let kind = unsafe { ev.type_ };
            if matches!(kind, BUTTON_PRESS | BUTTON_RELEASE) {
                let button = unsafe { ev.button };
                if button.window != self.action.win || button.button != 1 || !self.action.mapped {
                    continue;
                }
                // X11 grabs the pointer until release, even after a drag off the card.
                let inside = self.action.card.as_ref().is_some_and(|card| {
                    (0..card.width).contains(&button.x) && (0..card.height).contains(&button.y)
                });
                if kind == BUTTON_PRESS {
                    self.pressed = inside;
                } else if std::mem::take(&mut self.pressed)
                    && inside
                    && let Some(tx) = &self.resume
                    && self.action.expires_at.is_some_and(|at| Instant::now() < at)
                {
                    let _ = tx.send(());
                    self.hide_slot(false);
                }
            } else if kind == EXPOSE_EVENT {
                let expose = unsafe { ev.expose };
                if expose.count == 0 {
                    if expose.window == self.action.win {
                        blit_slot(&self.x11, self.dpy, self.visual, self.depth, &self.action);
                    } else if let Some(bat) = &self.battery
                        && expose.window == bat.win
                    {
                        blit_slot(&self.x11, self.dpy, self.visual, self.depth, bat);
                    }
                    unsafe {
                        (self.x11.flush)(self.dpy);
                    }
                }
            }
        }
    }
}

impl Drop for X11Backend {
    fn drop(&mut self) {
        if let Some(bat) = self.battery.take() {
            destroy_slot_window(&self.x11, self.dpy, bat);
        }
        let dummy = X11SlotWindow {
            win: 0,
            gc: ptr::null_mut(),
            mapped: false,
            expires_at: None,
            card: None,
        };
        let action = std::mem::replace(&mut self.action, dummy);
        destroy_slot_window(&self.x11, self.dpy, action);
        if self.owns_colormap && self.colormap != 0 {
            unsafe {
                (self.x11.free_colormap)(self.dpy, self.colormap);
            }
        }
        unsafe {
            (self.x11.close_display)(self.dpy);
        }
    }
}

fn pick_monitor(monitors: &[Rect], focus_pt: Option<(i32, i32)>) -> Option<Rect> {
    if monitors.is_empty() {
        return None;
    }
    if let Some((fx, fy)) = focus_pt
        && let Some(&m) = monitors.iter().find(|m| m.contains(fx, fy))
    {
        return Some(m);
    }
    Some(monitors[0])
}

fn intern(x11: &X11Api, dpy: *mut Display, name: &[u8]) -> Atom {
    unsafe { (x11.intern_atom)(dpy, name.as_ptr().cast::<c_char>(), 0) }
}

fn create_slot_window(
    x11: &X11Api,
    xfixes: Option<&XfixesApi>,
    dpy: *mut Display,
    root: Window,
    visual: *mut Visual,
    depth: c_int,
    colormap: Colormap,
) -> Option<X11SlotWindow> {
    let mut attrs: XSetWindowAttributes = unsafe { zeroed() };
    attrs.background_pixel = 0;
    attrs.border_pixel = 0;
    attrs.override_redirect = 1;
    attrs.save_under = 1;
    attrs.event_mask = EXPOSURE_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK;
    attrs.colormap = colormap;

    let mask = CW_BACK_PIXEL
        | CW_BORDER_PIXEL
        | CW_OVERRIDE_REDIRECT
        | CW_SAVE_UNDER
        | CW_EVENT_MASK
        | CW_COLORMAP;

    let win = unsafe {
        (x11.create_window)(
            dpy,
            root,
            0,
            0,
            1,
            1,
            0,
            depth,
            INPUT_OUTPUT,
            visual,
            mask,
            &mut attrs,
        )
    };
    if win == 0 {
        return None;
    }

    // Mark window as non-focusable notification overlay.
    let mut hints: XWmHints = unsafe { zeroed() };
    hints.flags = INPUT_HINT;
    hints.input = 0;
    unsafe {
        (x11.set_wm_hints)(dpy, win, &mut hints);
    }

    let wm_type = intern(x11, dpy, b"_NET_WM_WINDOW_TYPE\0");
    let type_notif = intern(x11, dpy, b"_NET_WM_WINDOW_TYPE_NOTIFICATION\0");
    if wm_type != 0 && type_notif != 0 {
        unsafe {
            (x11.change_property)(
                dpy,
                win,
                wm_type,
                XA_ATOM,
                32,
                PROP_MODE_REPLACE,
                (&type_notif as *const Atom).cast::<c_uchar>(),
                1,
            );
        }
    }

    let wm_state = intern(x11, dpy, b"_NET_WM_STATE\0");
    if wm_state != 0 {
        let states: [Atom; 4] = [
            intern(x11, dpy, b"_NET_WM_STATE_ABOVE\0"),
            intern(x11, dpy, b"_NET_WM_STATE_STICKY\0"),
            intern(x11, dpy, b"_NET_WM_STATE_SKIP_TASKBAR\0"),
            intern(x11, dpy, b"_NET_WM_STATE_SKIP_PAGER\0"),
        ];
        unsafe {
            (x11.change_property)(
                dpy,
                win,
                wm_state,
                XA_ATOM,
                32,
                PROP_MODE_REPLACE,
                states.as_ptr().cast::<c_uchar>(),
                states.len() as c_int,
            );
        }
    }

    set_input_shape(xfixes, dpy, win, false);

    let gc = unsafe { (x11.create_gc)(dpy, win, 0, ptr::null_mut()) };
    if gc.is_null() {
        unsafe {
            (x11.destroy_window)(dpy, win);
        }
        return None;
    }

    Some(X11SlotWindow {
        win,
        gc,
        mapped: false,
        expires_at: None,
        card: None,
    })
}

fn set_input_shape(xfixes: Option<&XfixesApi>, dpy: *mut Display, win: Window, clickable: bool) {
    let Some(xf) = xfixes else { return };
    unsafe {
        if clickable {
            // None restores the normal window input region, including after a resize.
            (xf.set_window_shape_region)(dpy, win, SHAPE_INPUT, 0, 0, 0);
        } else {
            let empty = (xf.create_region)(dpy, ptr::null(), 0);
            if empty != 0 {
                (xf.set_window_shape_region)(dpy, win, SHAPE_INPUT, 0, 0, empty);
                (xf.destroy_region)(dpy, empty);
            }
        }
    }
}

fn unmap_slot(x11: &X11Api, dpy: *mut Display, slot: &mut X11SlotWindow) {
    slot.expires_at = None;
    if slot.mapped {
        unsafe {
            (x11.unmap_window)(dpy, slot.win);
        }
        slot.mapped = false;
    }
}

fn destroy_slot_window(x11: &X11Api, dpy: *mut Display, slot: X11SlotWindow) {
    if !slot.gc.is_null() {
        unsafe {
            (x11.free_gc)(dpy, slot.gc);
        }
    }
    if slot.win != 0 {
        unsafe {
            (x11.destroy_window)(dpy, slot.win);
        }
    }
}

fn blit_slot(
    x11: &X11Api,
    dpy: *mut Display,
    visual: *mut Visual,
    depth: c_int,
    slot: &X11SlotWindow,
) {
    let Some(card) = &slot.card else {
        return;
    };
    let img = unsafe {
        (x11.create_image)(
            dpy,
            visual,
            depth as c_uint,
            Z_PIXMAP,
            0,
            card.pixels.as_ptr() as *mut c_char,
            card.width as c_uint,
            card.height as c_uint,
            32,
            card.width * 4,
        )
    };
    if img.is_null() {
        return;
    }
    unsafe {
        (x11.put_image)(
            dpy,
            slot.win,
            slot.gc,
            img,
            0,
            0,
            0,
            0,
            card.width as c_uint,
            card.height as c_uint,
        );
        // Detach Rust-owned buffer before freeing the XImage struct.
        (*img).data = ptr::null_mut();
        (x11.free)(img.cast());
    }
}

#[derive(Clone)]
enum SlotOp {
    Show(PopupRequest),
    Hide,
}

#[derive(Default)]
struct Pending {
    pointer: Option<Pointer>,
    action: Option<SlotOp>,
    battery: Option<SlotOp>,
    quit: bool,
}

fn create_wakeup_pipe() -> Option<(c_int, c_int)> {
    let mut fds = [-1 as c_int; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return None;
    }
    for &fd in &fds {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let _ = libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
    }
    Some((fds[0], fds[1]))
}

struct X11Worker {
    shared: Arc<Mutex<Pending>>,
    wake_write_fd: c_int,
    thread: Option<JoinHandle<()>>,
}

impl X11Worker {
    fn start() -> Option<Self> {
        let (read_fd, write_fd) = create_wakeup_pipe()?;
        let shared = Arc::new(Mutex::new(Pending::default()));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
        let thread_shared = Arc::clone(&shared);

        let handle = match thread::Builder::new()
            .name("padrelay-popup".to_string())
            .spawn(move || run_x11_worker(thread_shared, read_fd, ready_tx))
        {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    libc::close(read_fd);
                    libc::close(write_fd);
                }
                return None;
            }
        };

        match ready_rx.recv() {
            Ok(true) => Some(Self {
                shared,
                wake_write_fd: write_fd,
                thread: Some(handle),
            }),
            _ => {
                unsafe {
                    libc::close(write_fd);
                }
                let _ = handle.join();
                None
            }
        }
    }

    fn wake(&self) {
        if self.wake_write_fd >= 0 {
            let byte: u8 = 1;
            let _ = unsafe { libc::write(self.wake_write_fd, (&byte as *const u8).cast(), 1) };
        }
    }

    fn enqueue(&self, action: Option<SlotOp>, battery: Option<SlotOp>, pointer: Option<Pointer>) {
        {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(op) = action {
                guard.action = Some(op);
                guard.pointer = None;
            }
            if pointer.is_some() {
                guard.pointer = pointer;
            }
            if let Some(op) = battery {
                guard.battery = Some(op);
            }
        }
        self.wake();
    }
}

impl Drop for X11Worker {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            guard.quit = true;
        }
        self.wake();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        if self.wake_write_fd >= 0 {
            unsafe {
                libc::close(self.wake_write_fd);
            }
            self.wake_write_fd = -1;
        }
    }
}

fn run_x11_worker(
    shared: Arc<Mutex<Pending>>,
    wake_read_fd: c_int,
    ready_tx: mpsc::SyncSender<bool>,
) {
    let Some(mut backend) = X11Backend::open() else {
        unsafe {
            libc::close(wake_read_fd);
        }
        let _ = ready_tx.send(false);
        return;
    };

    let _ = ready_tx.send(true);
    let x11_fd = backend.connection_fd();
    let mut drain_buf = [0u8; 64];

    loop {
        let now = Instant::now();
        backend.expire_due(now);
        let timeout_ms = backend.next_timeout_ms(now);

        let mut pfds = [
            libc::pollfd {
                fd: wake_read_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: x11_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];

        let rc = unsafe { libc::poll(pfds.as_mut_ptr(), 2, timeout_ms) };
        if rc < 0 {
            let err = std::io::Error::last_os_error().raw_os_error();
            if err == Some(libc::EINTR) {
                continue;
            }
            break;
        }

        if (pfds[0].revents & libc::POLLIN) != 0 {
            loop {
                let n = unsafe {
                    libc::read(wake_read_fd, drain_buf.as_mut_ptr().cast(), drain_buf.len())
                };
                if n <= 0 {
                    break;
                }
            }
            let (quit, action_op, battery_op, pointer) = {
                let mut guard = shared.lock().unwrap_or_else(|e| e.into_inner());
                (
                    guard.quit,
                    guard.action.take(),
                    guard.battery.take(),
                    guard.pointer.take(),
                )
            };
            if quit {
                break;
            }
            if let Some(op) = action_op {
                match op {
                    SlotOp::Show(req) => backend.show_slot(&req),
                    SlotOp::Hide => backend.hide_slot(false),
                }
            }
            if let Some(pointer) = pointer {
                backend.pointer(pointer);
            }
            if let Some(op) = battery_op {
                match op {
                    SlotOp::Show(req) => backend.show_slot(&req),
                    SlotOp::Hide => backend.hide_slot(true),
                }
            }
        }

        if (pfds[1].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
            break;
        }
        if (pfds[1].revents & libc::POLLIN) != 0 {
            backend.drain_x11_events();
        }
    }

    drop(backend);
    unsafe {
        libc::close(wake_read_fd);
    }
}

pub(crate) struct LinuxPopup {
    worker: Option<X11Worker>,
    unavailable: bool,
}

impl LinuxPopup {
    pub(crate) const fn new() -> Self {
        Self {
            worker: None,
            unavailable: false,
        }
    }

    fn ensure_worker(&mut self) -> Option<&X11Worker> {
        if self.unavailable {
            return None;
        }
        if self.worker.is_none() {
            if !is_x11_session() {
                self.unavailable = true;
                return None;
            }
            match X11Worker::start() {
                Some(w) => self.worker = Some(w),
                None => {
                    self.unavailable = true;
                    return None;
                }
            }
        }
        self.worker.as_ref()
    }

    pub(crate) fn show(&mut self, req: PopupRequest) -> bool {
        let is_battery = req.battery;
        let Some(worker) = self.ensure_worker() else {
            return false;
        };
        if is_battery {
            worker.enqueue(None, Some(SlotOp::Show(req)), None);
        } else {
            worker.enqueue(Some(SlotOp::Show(req)), None, None);
        }
        true
    }

    pub(crate) fn pointer(&self, pointer: Pointer) {
        if let Some(worker) = &self.worker {
            worker.enqueue(None, None, Some(pointer));
        }
    }

    pub(crate) fn hide_slot(&mut self, battery: bool) {
        if let Some(worker) = &self.worker {
            if battery {
                worker.enqueue(None, Some(SlotOp::Hide), None);
            } else {
                worker.enqueue(Some(SlotOp::Hide), None, None);
            }
        }
    }

    pub(crate) fn hide_all(&mut self) {
        if let Some(worker) = &self.worker {
            worker.enqueue(Some(SlotOp::Hide), Some(SlotOp::Hide), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::popup::{COLOR_MINT, Corner};

    #[test]
    fn wayland_and_headless_env_detection() {
        assert!(is_wayland_env(Some("wayland-0"), Some("x11")));
        assert!(is_wayland_env(None, Some("wayland")));
        assert!(is_wayland_env(None, Some("WAYLAND")));
        assert!(!is_wayland_env(None, Some("x11")));
        assert!(!is_wayland_env(Some("  "), Some("x11")));

        assert!(!is_x11_available_env(
            Some("wayland-0"),
            Some("wayland"),
            Some(":0")
        ));
        assert!(!is_x11_available_env(None, Some("x11"), None));
        assert!(!is_x11_available_env(None, Some("x11"), Some("")));
        assert!(is_x11_available_env(None, Some("x11"), Some(":99")));
    }

    #[test]
    fn xft_dpi_parsing_and_monitor_selection() {
        assert_eq!(
            parse_xft_dpi("Xft.antialias:\t1\nXft.dpi:\t144\n"),
            Some(144)
        );
        assert_eq!(parse_xft_dpi("Xft.dpi: 192.0"), Some(192));
        assert_eq!(parse_xft_dpi("Xft.dpi: 12"), None);
        assert_eq!(parse_xft_dpi("no dpi here"), None);

        let monitors = [
            Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            Rect {
                left: 1920,
                top: 0,
                right: 4480,
                bottom: 1440,
            },
        ];
        assert_eq!(
            pick_monitor(&monitors, Some((2500, 500))),
            Some(monitors[1])
        );
        assert_eq!(pick_monitor(&monitors, Some((500, 500))), Some(monitors[0]));
        assert_eq!(pick_monitor(&monitors, None), Some(monitors[0]));
    }

    #[test]
    fn linux_card_renders_both_cairo_and_fallback_font() {
        let req_set = PopupRequest {
            caption: "Active".to_string(),
            primary: "Driving".to_string(),
            corner: Corner::TopRight,
            duration_ms: 2000,
            battery: false,
            resume: None,
        };
        let req_bat = PopupRequest {
            caption: "Low battery".to_string(),
            primary: "15% remaining".to_string(),
            corner: Corner::BottomLeft,
            duration_ms: 4000,
            battery: true,
            resume: None,
        };

        // Fallback bitmap font path (zero Cairo).
        for (req, accent) in [(&req_set, COLOR_MINT), (&req_bat, COLOR_CORAL)] {
            let card = render_card_linux(req, 96, true, None);
            assert!(card.width >= BASE_MIN_WIDTH && card.width <= BASE_MAX_WIDTH);
            assert_eq!(card.height, BASE_HEIGHT);
            assert_eq!(card.pixels[3], 0);
            let center = ((card.height / 2) * card.width + (card.width / 2)) as usize * 4;
            assert_eq!(card.pixels[center + 3], 255);
            let mut text_px = 0usize;
            let mut accent_px = 0usize;
            for px in card.pixels.as_chunks::<4>().0 {
                if px[3] == 255 && px[2] == accent[0] && px[1] == accent[1] && px[0] == accent[2] {
                    accent_px += 1;
                }
                if px[3] == 255 && px[2] > 200 && px[1] > 200 && px[0] > 200 {
                    text_px += 1;
                }
            }
            assert!(accent_px >= 40);
            assert!(text_px >= 20);
        }

        // Cairo path when libcairo.so.2 is present on the host.
        if let Some(cairo) = CairoApi::load() {
            let card = render_card_linux(&req_set, 144, true, Some(&cairo));
            assert_eq!(card.height, scale_px(BASE_HEIGHT, 144));
            assert_eq!(card.pixels[3], 0);
        }
    }

    #[test]
    fn x11_popup_lifecycle_under_isolated_xvfb_or_headless_fallback() {
        let mut popup = crate::popup::Popup::new();
        // Disabled always returns true without starting a worker.
        assert!(popup.show("Active", "Driving", 4, 500, false));

        if !is_x11_session() {
            // Headless or Wayland: returns false so caller falls back to tray.notify.
            assert!(!popup.show("Active", "Driving", 0, 500, false));
            return;
        }

        // Only open a real X11 connection when explicitly running under an
        // isolated Xvfb display so standard `cargo test` never maps windows on
        // a user's live desktop.
        if std::env::var_os("PADRELAY_TEST_XVFB").is_none() {
            return;
        }

        assert!(popup.show("Active", "Driving", 0, 300, false));
        // Safe rapid replacement + independent battery slot.
        assert!(popup.show("Active", "Menu", 2, 300, false));
        assert!(popup.show("Low battery", "15% remaining", 2, 300, true));
        // Allow expiration timer to fire cleanly.
        thread::sleep(Duration::from_millis(380));
        // Clean hide & drop.
        assert!(popup.show("", "", 4, 0, false));
    }
}

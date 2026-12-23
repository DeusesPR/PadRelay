//! Native Win32 non-focus-stealing layered status popup.
//!
//! Uses a single lazy background thread blocked in `GetMessageW` (zero idle
//! CPU), `WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_LAYERED
//! | WS_EX_TOOLWINDOW`, and `UpdateLayeredWindow` with a premultiplied 32-bit
//! top-down BGRA DIB. Only the Test reminder drops WS_EX_TRANSPARENT.

use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use super::{
    BASE_HEIGHT, BASE_MAX_WIDTH, BASE_MIN_WIDTH, BASE_TEXT_LEFT, COLOR_AMBER, COLOR_TEXT_MAIN,
    COLOR_TEXT_MUTED, Pointer, PopupRequest, Rect, apply_rounded_alpha_mask_bgra, compute_bounds,
    paint_card_chrome_bgra, scale_px, stack_work_area,
};

type Hwnd = isize;
type HInstance = isize;
type HMenu = isize;
type HIcon = isize;
type HCursor = isize;
type HBrush = isize;
type HMonitor = isize;
type Hdc = isize;
type HBitmap = isize;
type HFont = isize;
type HGdiObj = isize;
type WParam = usize;
type LParam = isize;
type LResult = isize;

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

const POPUP_EX_STYLE: u32 =
    WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW;

const GWL_EXSTYLE: i32 = -20;
const WM_SETCURSOR: u32 = 0x0020;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_DISPLAYCHANGE: u32 = 0x007E;
const WM_NCHITTEST: u32 = 0x0084;
const WM_TIMER: u32 = 0x0113;
const WM_APP: u32 = 0x8000;

const WM_APP_WAKE: u32 = WM_APP + 50;
const WM_APP_QUIT: u32 = WM_APP + 51;

const HTTRANSPARENT: LResult = -1;
const MA_NOACTIVATE: LResult = 3;

const SW_HIDE: i32 = 0;
const HWND_TOPMOST: Hwnd = -1;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_HIDEWINDOW: u32 = 0x0080;

const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
const MONITOR_DEFAULTTONEAREST: u32 = 2;

const SPI_GETWORKAREA: u32 = 0x0030;

const ULW_ALPHA: u32 = 0x0000_0002;
const AC_SRC_OVER: u8 = 0;
const AC_SRC_ALPHA: u8 = 1;

const DIB_RGB_COLORS: u32 = 0;
const BI_RGB: u32 = 0;
const TRANSPARENT_BK: i32 = 1;

const FW_SEMIBOLD: i32 = 600;
const DEFAULT_CHARSET: u8 = 1;
const OUT_DEFAULT_PRECIS: u8 = 0;
const CLIP_DEFAULT_PRECIS: u8 = 0;
const ANTIALIASED_QUALITY: u8 = 4;
const DEFAULT_PITCH: u8 = 0;

const DT_LEFT: u32 = 0x0000_0000;
const DT_VCENTER: u32 = 0x0000_0004;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_CALCRECT: u32 = 0x0000_0400;
const DT_NOPREFIX: u32 = 0x0000_0800;
const DT_END_ELLIPSIS: u32 = 0x0000_8000;

const TIMER_HIDE_ID: usize = 1;
const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;

static CLASS_COUNTER: AtomicUsize = AtomicUsize::new(1);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl WinRect {
    const fn into_rect(self) -> Rect {
        Rect {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    w_param: WParam,
    l_param: LParam,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(Hwnd, u32, WParam, LParam) -> LResult,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HInstance,
    h_icon: HIcon,
    h_cursor: HCursor,
    hbr_background: HBrush,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: HIcon,
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: WinRect,
    rc_work: WinRect,
    dw_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BitmapInfo {
    bmi_header: BitmapInfoHeader,
    bmi_colors: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LogFontW {
    lf_height: i32,
    lf_width: i32,
    lf_escapement: i32,
    lf_orientation: i32,
    lf_weight: i32,
    lf_italic: u8,
    lf_underline: u8,
    lf_strike_out: u8,
    lf_char_set: u8,
    lf_out_precision: u8,
    lf_clip_precision: u8,
    lf_quality: u8,
    lf_pitch_and_family: u8,
    lf_face_name: [u16; 32],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> HInstance;
    fn GetProcAddress(h_module: HInstance, lp_proc_name: *const u8) -> *const core::ffi::c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn UnregisterClassW(lp_class_name: *const u16, h_instance: HInstance) -> i32;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: Hwnd,
        h_menu: HMenu,
        h_instance: HInstance,
        lp_param: *const core::ffi::c_void,
    ) -> Hwnd;
    fn DestroyWindow(h_wnd: Hwnd) -> i32;
    fn DefWindowProcW(h_wnd: Hwnd, msg: u32, w_param: WParam, l_param: LParam) -> LResult;
    fn GetMessageW(
        lp_msg: *mut Msg,
        h_wnd: Hwnd,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> i32;
    fn TranslateMessage(lp_msg: *const Msg) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> LResult;
    fn PostMessageW(h_wnd: Hwnd, msg: u32, w_param: WParam, l_param: LParam) -> i32;
    fn PostQuitMessage(n_exit_code: i32);
    fn ShowWindow(h_wnd: Hwnd, n_cmd_show: i32) -> i32;
    fn IsWindowVisible(window: Hwnd) -> i32;
    fn GetWindowLongW(hwnd: Hwnd, index: i32) -> u32;
    fn SetWindowLongW(hwnd: Hwnd, index: i32, value: u32) -> u32;
    fn SetCapture(hwnd: Hwnd) -> Hwnd;
    fn GetCapture() -> Hwnd;
    fn ReleaseCapture() -> i32;
    fn LoadCursorW(instance: HInstance, name: *const u16) -> HCursor;
    fn SetCursor(cursor: HCursor) -> HCursor;
    fn SetWindowPos(
        h_wnd: Hwnd,
        h_wnd_insert_after: Hwnd,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        u_flags: u32,
    ) -> i32;
    fn SetTimer(
        h_wnd: Hwnd,
        n_id_event: usize,
        u_elapse: u32,
        lp_timer_func: *const core::ffi::c_void,
    ) -> usize;
    fn KillTimer(h_wnd: Hwnd, u_id_event: usize) -> i32;
    fn UpdateLayeredWindow(
        h_wnd: Hwnd,
        hdc_dst: Hdc,
        ppt_dst: *const Point,
        psize: *const Size,
        hdc_src: Hdc,
        ppt_src: *const Point,
        cr_key: u32,
        pblend: *const BlendFunction,
        dw_flags: u32,
    ) -> i32;
    fn GetForegroundWindow() -> Hwnd;
    fn MonitorFromWindow(h_wnd: Hwnd, dw_flags: u32) -> HMonitor;
    fn GetMonitorInfoW(h_monitor: HMonitor, lpmi: *mut MonitorInfo) -> i32;
    fn SystemParametersInfoW(
        ui_action: u32,
        ui_param: u32,
        pv_param: *mut core::ffi::c_void,
        f_win_ini: u32,
    ) -> i32;
    fn DrawTextW(
        hdc: Hdc,
        lpch_text: *const u16,
        cch_text: i32,
        lprc: *mut WinRect,
        format: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
    fn DeleteDC(hdc: Hdc) -> i32;
    fn CreateDIBSection(
        hdc: Hdc,
        pbmi: *const BitmapInfo,
        usage: u32,
        ppv_bits: *mut *mut core::ffi::c_void,
        h_section: isize,
        offset: u32,
    ) -> HBitmap;
    fn SelectObject(hdc: Hdc, h: HGdiObj) -> HGdiObj;
    fn DeleteObject(ho: HGdiObj) -> i32;
    fn CreateFontIndirectW(lplf: *const LogFontW) -> HFont;
    fn SetBkMode(hdc: Hdc, mode: i32) -> i32;
    fn SetTextColor(hdc: Hdc, color: u32) -> u32;
    fn GdiFlush() -> i32;
}

type SetThreadDpiAwarenessContextFn = unsafe extern "system" fn(isize) -> isize;
type GetDpiForWindowFn = unsafe extern "system" fn(Hwnd) -> u32;

struct DpiProcs {
    set_thread_dpi: Option<SetThreadDpiAwarenessContextFn>,
    get_window_dpi: Option<GetDpiForWindowFn>,
}

impl DpiProcs {
    fn load() -> Self {
        let user32_name = to_wide("user32.dll");
        let hmod = unsafe { GetModuleHandleW(user32_name.as_ptr()) };
        if hmod == 0 {
            return Self {
                set_thread_dpi: None,
                get_window_dpi: None,
            };
        }
        let set_ptr =
            unsafe { GetProcAddress(hmod, c"SetThreadDpiAwarenessContext".as_ptr().cast()) };
        let get_ptr = unsafe { GetProcAddress(hmod, c"GetDpiForWindow".as_ptr().cast()) };
        Self {
            set_thread_dpi: if set_ptr.is_null() {
                None
            } else {
                Some(unsafe {
                    core::mem::transmute::<*const core::ffi::c_void, SetThreadDpiAwarenessContextFn>(
                        set_ptr,
                    )
                })
            },
            get_window_dpi: if get_ptr.is_null() {
                None
            } else {
                Some(unsafe {
                    core::mem::transmute::<*const core::ffi::c_void, GetDpiForWindowFn>(get_ptr)
                })
            },
        }
    }

    fn enable_per_monitor_v2(&self) {
        if let Some(f) = self.set_thread_dpi {
            unsafe {
                let _ = f(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
        }
    }

    fn window_dpi(&self, hwnd: Hwnd) -> i32 {
        if let Some(f) = self.get_window_dpi {
            let dpi = unsafe { f(hwnd) } as i32;
            if (48..=768).contains(&dpi) {
                return dpi;
            }
        }
        96
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn to_wide_no_nul(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().collect()
}

const fn colorref(rgb: [u8; 3]) -> u32 {
    (rgb[0] as u32) | ((rgb[1] as u32) << 8) | ((rgb[2] as u32) << 16)
}

fn create_ui_font(pixel_height: i32, weight: i32) -> HFont {
    let mut lf: LogFontW = unsafe { zeroed() };
    lf.lf_height = -pixel_height.max(8);
    lf.lf_weight = weight;
    lf.lf_char_set = DEFAULT_CHARSET;
    lf.lf_out_precision = OUT_DEFAULT_PRECIS;
    lf.lf_clip_precision = CLIP_DEFAULT_PRECIS;
    lf.lf_quality = ANTIALIASED_QUALITY;
    lf.lf_pitch_and_family = DEFAULT_PITCH;
    for (dst, unit) in lf.lf_face_name[..31]
        .iter_mut()
        .zip(OsStr::new("Segoe UI").encode_wide())
    {
        *dst = unit;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

fn measure_text_width(hdc: Hdc, font: HFont, wide: &[u16]) -> i32 {
    if wide.is_empty() {
        return 0;
    }
    let prev = unsafe { SelectObject(hdc, font) };
    let mut rc = WinRect::default();
    unsafe {
        DrawTextW(
            hdc,
            wide.as_ptr(),
            wide.len() as i32,
            &mut rc,
            DT_SINGLELINE | DT_CALCRECT | DT_NOPREFIX,
        );
        SelectObject(hdc, prev);
    }
    (rc.right - rc.left).max(0)
}

struct DibSurface {
    hdc: Hdc,
    hbmp: HBitmap,
    old_bmp: HGdiObj,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl DibSurface {
    fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let hdc = unsafe { CreateCompatibleDC(0) };
        if hdc == 0 {
            return None;
        }
        let mut bmi: BitmapInfo = unsafe { zeroed() };
        bmi.bmi_header.bi_size = size_of::<BitmapInfoHeader>() as u32;
        bmi.bmi_header.bi_width = width;
        bmi.bmi_header.bi_height = -height; // top-down
        bmi.bmi_header.bi_planes = 1;
        bmi.bmi_header.bi_bit_count = 32;
        bmi.bmi_header.bi_compression = BI_RGB;

        let mut raw_bits: *mut core::ffi::c_void = ptr::null_mut();
        let hbmp = unsafe { CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut raw_bits, 0, 0) };
        if hbmp == 0 || raw_bits.is_null() {
            unsafe {
                if hbmp != 0 {
                    DeleteObject(hbmp);
                }
                DeleteDC(hdc);
            }
            return None;
        }
        let old_bmp = unsafe { SelectObject(hdc, hbmp) };
        Some(Self {
            hdc,
            hbmp,
            old_bmp,
            bits: raw_bits.cast::<u8>(),
            width,
            height,
        })
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            if self.hdc != 0 {
                if self.old_bmp != 0 {
                    SelectObject(self.hdc, self.old_bmp);
                }
                if self.hbmp != 0 {
                    DeleteObject(self.hbmp);
                }
                DeleteDC(self.hdc);
            }
        }
    }
}

/// Renders a complete premultiplied 32-bit BGRA popup card into an offscreen
/// DIB surface. Performs zero window creation or desktop side effects.
fn render_popup_dib(req: &PopupRequest, dpi: i32) -> Option<DibSurface> {
    let dpi = dpi.clamp(48, 768);
    let height = scale_px(BASE_HEIGHT, dpi).max(24);
    let min_w = scale_px(BASE_MIN_WIDTH, dpi);
    let max_w = scale_px(BASE_MAX_WIDTH, dpi).max(min_w);

    let caption_font = create_ui_font(scale_px(13, dpi), FW_SEMIBOLD);
    let primary_font = create_ui_font(scale_px(18, dpi), FW_SEMIBOLD);
    if caption_font == 0 || primary_font == 0 {
        unsafe {
            if caption_font != 0 {
                DeleteObject(caption_font);
            }
            if primary_font != 0 {
                DeleteObject(primary_font);
            }
        }
        return None;
    }

    let caption_wide = to_wide_no_nul(&req.caption);
    let primary_wide = to_wide_no_nul(&req.primary);

    let measure_dc = unsafe { CreateCompatibleDC(0) };
    let (cap_w, pri_w) = if measure_dc != 0 {
        let cw = measure_text_width(measure_dc, caption_font, &caption_wide);
        let pw = measure_text_width(measure_dc, primary_font, &primary_wide);
        unsafe {
            DeleteDC(measure_dc);
        }
        (cw, pw)
    } else {
        (0, 0)
    };

    let text_left = scale_px(BASE_TEXT_LEFT, dpi);
    let right_pad = scale_px(18, dpi);
    let needed_w = text_left + cap_w.max(pri_w) + right_pad;
    let width = needed_w.clamp(min_w, max_w);

    let Some(mut dib) = DibSurface::new(width, height) else {
        unsafe {
            DeleteObject(caption_font);
            DeleteObject(primary_font);
        }
        return None;
    };

    paint_card_chrome_bgra(dib.pixels_mut(), width, height, dpi, req.battery);

    unsafe {
        SetBkMode(dib.hdc, TRANSPARENT_BK);
        let right = (width - scale_px(14, dpi)).max(text_left + 1);

        let cap_color = if req.battery {
            colorref(COLOR_AMBER)
        } else {
            colorref(COLOR_TEXT_MUTED)
        };
        let prev = SelectObject(dib.hdc, caption_font);
        SetTextColor(dib.hdc, cap_color);
        let mut cap_rc = WinRect {
            left: text_left,
            top: scale_px(10, dpi),
            right,
            bottom: scale_px(29, dpi),
        };
        DrawTextW(
            dib.hdc,
            caption_wide.as_ptr(),
            caption_wide.len() as i32,
            &mut cap_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );

        SelectObject(dib.hdc, primary_font);
        SetTextColor(dib.hdc, colorref(COLOR_TEXT_MAIN));
        let mut pri_rc = WinRect {
            left: text_left,
            top: scale_px(28, dpi),
            right,
            bottom: scale_px(55, dpi),
        };
        DrawTextW(
            dib.hdc,
            primary_wide.as_ptr(),
            primary_wide.len() as i32,
            &mut pri_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );

        SelectObject(dib.hdc, prev);
        DeleteObject(caption_font);
        DeleteObject(primary_font);
        GdiFlush();
    }

    apply_rounded_alpha_mask_bgra(dib.pixels_mut(), width, height, dpi);
    Some(dib)
}

pub(crate) fn work_area(monitor: HMonitor) -> Option<Rect> {
    let mut info: MonitorInfo = unsafe { zeroed() };
    info.cb_size = size_of::<MonitorInfo>() as u32;
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then(|| info.rc_work.into_rect())
}

fn foreground_work_area_and_dpi(hwnd: Hwnd, dpi_procs: &DpiProcs) -> (Rect, i32) {
    let fg = unsafe { GetForegroundWindow() };
    let target_mon = unsafe {
        let m = if fg != 0 {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
        } else {
            0
        };
        if m != 0 {
            m
        } else {
            MonitorFromWindow(0, MONITOR_DEFAULTTOPRIMARY)
        }
    };

    let mut work = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    if target_mon != 0 {
        work = work_area(target_mon).unwrap_or(work);
    } else {
        let mut rc = WinRect::default();
        if unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                (&mut rc as *mut WinRect).cast::<core::ffi::c_void>(),
                0,
            )
        } != 0
        {
            work = rc.into_rect();
        }
    }

    // Move the hidden popup window onto the foreground monitor before querying
    // its DPI so a DPI-unaware fullscreen game does not force 96 DPI on a
    // scaled display.
    let current_mon = unsafe { MonitorFromWindow(hwnd, 0) };
    if target_mon != 0 && current_mon != target_mon {
        unsafe {
            SetWindowPos(
                hwnd,
                0,
                work.left,
                work.top,
                1,
                1,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_HIDEWINDOW,
            );
        }
    }
    let dpi = dpi_procs.window_dpi(hwnd);
    (work, dpi)
}

fn update_layered(hwnd: Hwnd, dib: &DibSurface, bounds: Rect) -> bool {
    let pt_dst = Point {
        x: bounds.left,
        y: bounds.top,
    };
    let pt_src = Point { x: 0, y: 0 };
    let size = Size {
        cx: dib.width,
        cy: dib.height,
    };
    let blend = BlendFunction {
        blend_op: AC_SRC_OVER,
        blend_flags: 0,
        source_constant_alpha: 255,
        alpha_format: AC_SRC_ALPHA,
    };
    unsafe {
        UpdateLayeredWindow(
            hwnd, 0, &pt_dst, &size, dib.hdc, &pt_src, 0, &blend, ULW_ALPHA,
        ) != 0
    }
}

fn present_layered(hwnd: Hwnd, dib: &DibSurface, bounds: Rect, duration_ms: u32) {
    unsafe { KillTimer(hwnd, TIMER_HIDE_ID) };
    if update_layered(hwnd, dib, bounds)
        && unsafe { SetTimer(hwnd, TIMER_HIDE_ID, duration_ms, ptr::null()) } != 0
    {
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
    } else {
        hide_hwnd(hwnd);
    }
}

fn release_press(hwnd: Hwnd) -> bool {
    unsafe { GetCapture() == hwnd && ReleaseCapture() != 0 }
}

fn hide_hwnd(hwnd: Hwnd) {
    if hwnd != 0 {
        release_press(hwnd);
        unsafe {
            KillTimer(hwnd, TIMER_HIDE_ID);
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: Hwnd,
    msg: u32,
    w_param: WParam,
    l_param: LParam,
) -> LResult {
    match msg {
        WM_NCHITTEST if unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } & WS_EX_TRANSPARENT != 0 => {
            HTTRANSPARENT
        }
        WM_SETCURSOR => {
            unsafe { SetCursor(LoadCursorW(0, 32649 as *const u16)) }; // IDC_HAND
            1
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        WM_TIMER | WM_CLOSE | WM_DISPLAYCHANGE => {
            hide_hwnd(hwnd);
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_HIDE_ID);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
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
    wake_posted: bool,
}

struct WorkerHandle {
    shared: Arc<Mutex<Pending>>,
    hwnd: Hwnd,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    fn start() -> Option<Self> {
        let shared = Arc::new(Mutex::new(Pending::default()));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Option<Hwnd>>(1);
        let thread_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("padrelay-popup".to_string())
            .spawn(move || run_worker(thread_shared, ready_tx))
            .ok()?;

        match ready_rx.recv() {
            Ok(Some(hwnd)) => Some(Self {
                shared,
                hwnd,
                thread: Some(handle),
            }),
            _ => {
                let _ = handle.join();
                None
            }
        }
    }

    fn enqueue(&self, action: Option<SlotOp>, battery: Option<SlotOp>, pointer: Option<Pointer>) {
        let should_post = {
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
            if !guard.wake_posted {
                guard.wake_posted = true;
                true
            } else {
                false
            }
        };
        if should_post && self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd, WM_APP_WAKE, 0, 0);
            }
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd, WM_APP_QUIT, 0, 0);
            }
            self.hwnd = 0;
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn create_popup_window(class_name: &[u16], title: &[u16], hinstance: HInstance) -> Hwnd {
    unsafe {
        CreateWindowExW(
            POPUP_EX_STYLE,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            0,
            0,
            hinstance,
            ptr::null(),
        )
    }
}

fn run_worker(shared: Arc<Mutex<Pending>>, ready_tx: mpsc::SyncSender<Option<Hwnd>>) {
    let dpi_procs = DpiProcs::load();
    dpi_procs.enable_per_monitor_v2();

    let hinstance = unsafe { GetModuleHandleW(ptr::null()) };
    let seq = CLASS_COUNTER.fetch_add(1, Ordering::Relaxed);
    let class_name = to_wide(&format!("PadRelayNextPopup_{}_{}", std::process::id(), seq));
    let title = to_wide("PadRelay");

    let wc = WndClassExW {
        cb_size: size_of::<WndClassExW>() as u32,
        style: 0,
        lpfn_wnd_proc: popup_wnd_proc,
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinstance,
        h_icon: 0,
        h_cursor: 0,
        hbr_background: 0,
        lpsz_menu_name: ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: 0,
    };

    if unsafe { RegisterClassExW(&wc) } == 0 {
        let _ = ready_tx.send(None);
        return;
    }

    let action_hwnd = create_popup_window(&class_name, &title, hinstance);
    if action_hwnd == 0 {
        unsafe {
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
        let _ = ready_tx.send(None);
        return;
    }

    let _ = ready_tx.send(Some(action_hwnd));

    let mut battery_hwnd: Hwnd = 0;
    let mut resume: Option<mpsc::Sender<()>> = None;
    let mut target = Rect::default();
    let mut reminder = None;
    let mut base = Vec::new();
    let mut msg: Msg = unsafe { zeroed() };

    while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
        if msg.message == WM_APP_QUIT {
            break;
        }
        if msg.message == WM_APP_WAKE {
            let (action_op, battery_op, pointer) = {
                let mut guard = shared.lock().unwrap_or_else(|e| e.into_inner());
                guard.wake_posted = false;
                (
                    guard.action.take(),
                    guard.battery.take(),
                    guard.pointer.take(),
                )
            };

            if let Some(op) = action_op {
                release_press(action_hwnd);
                resume = None;
                reminder = None;
                base.clear();
                match op {
                    SlotOp::Hide => hide_hwnd(action_hwnd),
                    SlotOp::Show(req) => {
                        let (work, dpi) = foreground_work_area_and_dpi(action_hwnd, &dpi_procs);
                        if let Some(dib) = render_popup_dib(&req, dpi) {
                            let bounds =
                                compute_bounds(work, dib.width, dib.height, dpi, req.corner);
                            resume = req.resume;
                            target = bounds;
                            let style = if resume.is_some() {
                                POPUP_EX_STYLE & !WS_EX_TRANSPARENT
                            } else {
                                POPUP_EX_STYLE
                            };
                            unsafe { SetWindowLongW(action_hwnd, GWL_EXSTYLE, style) };
                            present_layered(action_hwnd, &dib, bounds, req.duration_ms);
                            if resume.is_some() {
                                reminder = Some(dib);
                            }
                        } else {
                            hide_hwnd(action_hwnd);
                        }
                    }
                }
            }

            if let Some(pointer) = pointer
                && let Some(dib) = reminder.as_mut()
                && let Some(tx) = &resume
                && unsafe { IsWindowVisible(action_hwnd) } != 0
            {
                if pointer == Pointer::Click {
                    hide_hwnd(action_hwnd);
                    let _ = tx.send(());
                } else {
                    let (w, h) = (dib.width, dib.height);
                    pointer.paint(dib.pixels_mut(), &mut base, w, h);
                    update_layered(action_hwnd, dib, target);
                }
            }

            if let Some(op) = battery_op {
                match op {
                    SlotOp::Hide => hide_hwnd(battery_hwnd),
                    SlotOp::Show(req) => {
                        if battery_hwnd == 0 {
                            battery_hwnd = create_popup_window(&class_name, &title, hinstance);
                        }
                        if battery_hwnd != 0 {
                            let (work, dpi) =
                                foreground_work_area_and_dpi(battery_hwnd, &dpi_procs);
                            if let Some(dib) = render_popup_dib(&req, dpi) {
                                let stacked =
                                    stack_work_area(work, dib.height, dpi, req.corner, true);
                                let bounds =
                                    compute_bounds(stacked, dib.width, dib.height, dpi, req.corner);
                                present_layered(battery_hwnd, &dib, bounds, req.duration_ms);
                            } else {
                                hide_hwnd(battery_hwnd);
                            }
                        }
                    }
                }
            }
            continue;
        }

        // Capture only a press that started on this reminder. Wait for the
        // release so a stray mouse-up cannot trigger Play or reach the game.
        if msg.hwnd == action_hwnd
            && resume.is_some()
            && unsafe { IsWindowVisible(action_hwnd) } != 0
        {
            match msg.message {
                WM_LBUTTONDOWN => {
                    unsafe { SetCapture(action_hwnd) };
                    continue;
                }
                WM_LBUTTONUP => {
                    let x = msg.l_param as i16 as i32;
                    let y = (msg.l_param >> 16) as i16 as i32;
                    if release_press(action_hwnd)
                        && (0..target.width()).contains(&x)
                        && (0..target.height()).contains(&y)
                        && let Some(tx) = resume.take()
                    {
                        hide_hwnd(action_hwnd);
                        let _ = tx.send(());
                    }
                    continue;
                }
                _ => {}
            }
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        if battery_hwnd != 0 {
            DestroyWindow(battery_hwnd);
        }
        DestroyWindow(action_hwnd);
        PostQuitMessage(0);
        UnregisterClassW(class_name.as_ptr(), hinstance);
    }
}

pub(crate) struct WindowsPopup {
    worker: Option<WorkerHandle>,
    unavailable: bool,
}

impl WindowsPopup {
    pub(crate) const fn new() -> Self {
        Self {
            worker: None,
            unavailable: false,
        }
    }

    fn ensure_worker(&mut self) -> Option<&WorkerHandle> {
        if self.unavailable {
            return None;
        }
        if self.worker.is_none() {
            match WorkerHandle::start() {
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
    fn win32_abi_struct_sizes_match() {
        assert_eq!(size_of::<MonitorInfo>(), 40);
        assert_eq!(size_of::<BitmapInfoHeader>(), 40);
        assert_eq!(size_of::<BlendFunction>(), 4);
        assert_eq!(size_of::<LogFontW>(), 92);
    }

    #[test]
    fn offscreen_dib_renders_mint_and_amber_cards_without_windows() {
        for (dpi, battery, title, msg) in [
            (96, false, "Active", "Driving"),
            (144, false, "Restored", "Base controls"),
            (192, true, "Low battery", "15% remaining"),
            (
                120,
                false,
                "Active",
                "Extremely long action set name that should ellipsize cleanly inside the card",
            ),
        ] {
            let req = PopupRequest {
                caption: title.to_string(),
                primary: msg.to_string(),
                corner: Corner::TopRight,
                duration_ms: 2000,
                battery,
                resume: None,
            };
            let mut dib = render_popup_dib(&req, dpi).expect("offscreen DIB");
            let min_w = scale_px(BASE_MIN_WIDTH, dpi);
            let max_w = scale_px(BASE_MAX_WIDTH, dpi);
            assert!(
                dib.width >= min_w && dib.width <= max_w,
                "width {} out of [{}, {}] at dpi {}",
                dib.width,
                min_w,
                max_w,
                dpi
            );
            assert_eq!(dib.height, scale_px(BASE_HEIGHT, dpi));

            let w = dib.width;
            let h = dib.height;
            let px = dib.pixels_mut();
            // Corner pixel transparent, center pixel opaque.
            assert_eq!(px[3], 0);
            let center = ((h / 2) * w + (w / 2)) as usize * 4;
            assert_eq!(px[center + 3], 255);

            // Verify high-contrast text pixels were drawn (bright luminance inside text area).
            let mut bright_text_px = 0usize;
            let mut accent_px = 0usize;
            let accent = if battery { COLOR_AMBER } else { COLOR_MINT };
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) as usize * 4;
                    let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
                    if a == 255 && r == accent[0] && g == accent[1] && b == accent[2] {
                        accent_px += 1;
                    }
                    if a == 255
                        && x >= scale_px(BASE_TEXT_LEFT, dpi)
                        && r > 180
                        && g > 180
                        && b > 180
                    {
                        bright_text_px += 1;
                    }
                }
            }
            assert!(accent_px >= 40, "missing accent pixels at dpi {dpi}");
            assert!(
                bright_text_px >= 20,
                "missing rendered text pixels at dpi {dpi}"
            );
        }
    }

    #[test]
    fn hide_before_start_does_not_spawn_worker() {
        let mut p = WindowsPopup::new();
        p.hide_slot(false);
        p.hide_slot(true);
        p.hide_all();
        assert!(p.worker.is_none());
    }
}

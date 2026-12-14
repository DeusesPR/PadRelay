//! Fit the first editor window to its monitor once. The window manager owns
//! all subsequent resizing, including user-selected tiling and snapping.
use slint::{PhysicalSize, Window, winit_030::WinitWindowAccessor};

fn fit(available: PhysicalSize, outer: PhysicalSize, client: PhysicalSize) -> Option<PhysicalSize> {
    if available.width == 0 || available.height == 0 || client.width == 0 || client.height == 0 {
        return None;
    }
    let width = client
        .width
        .saturating_sub(outer.width.saturating_sub(available.width));
    let height = client
        .height
        .saturating_sub(outer.height.saturating_sub(available.height));
    let size = PhysicalSize::new(width, height);
    (width != 0 && height != 0 && size != client).then_some(size)
}

// Return false until the editor is actually visible. In particular a
// sign-in launch must not unminimize itself to determine the screen size.
pub fn first_show(window: &Window) -> bool {
    if !window.is_visible() || window.is_minimized() {
        return false;
    }
    if window.is_maximized() || window.is_fullscreen() {
        return true;
    }
    let Some(target) = window.with_winit_window(|native| {
        let monitor = native.current_monitor()?;
        let bounds = monitor.size();
        let size = native.inner_size();
        let outer = native.outer_size();
        #[cfg(windows)]
        let available = {
            use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows;
            crate::popup::work_area(monitor.hmonitor())
                .map(|area| PhysicalSize::new(area.width() as u32, area.height() as u32))
                .unwrap_or(PhysicalSize::new(bounds.width, bounds.height))
        };
        #[cfg(not(windows))]
        let available = {
            // Some compositors expose only the full display bounds. Allow
            // for desktop panels and let the WM choose the maximized area.
            let margin = (64. * native.scale_factor()).round() as u32;
            PhysicalSize::new(bounds.width, bounds.height.saturating_sub(margin))
        };
        fit(
            available,
            PhysicalSize::new(outer.width, outer.height),
            PhysicalSize::new(size.width, size.height),
        )
    }) else {
        return false;
    };
    if let Some(size) = target {
        // Set the restore size too. On displays with no window manager,
        // maximizing alone has no effect.
        window.set_size(size);
        window.set_maximized(true);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_oversized_window_needs_fitting() {
        let px = PhysicalSize::new;
        let preferred = px(1360, 810);
        let framed = px(1376, 849);
        assert_eq!(fit(px(1920, 1032), framed, preferred), None);
        assert_eq!(fit(framed, framed, preferred), None);
        assert_eq!(fit(px(1366, 720), framed, preferred), Some(px(1350, 681)));
        assert_eq!(fit(px(1280, 960), framed, preferred), Some(px(1264, 810)));
        assert_eq!(fit(px(1920, 703), framed, preferred), Some(px(1360, 664)));
        assert_eq!(fit(px(0, 0), framed, preferred), None);
        // Account for decorations in physical pixels at 150% scaling.
        assert_eq!(
            fit(px(1920, 1008), px(2064, 1274), px(2040, 1215)),
            Some(px(1896, 949))
        );
    }
}

//! Native Windows window-frame tweaks for the borderless main window.

use std::ffi::c_void;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};

/// Windows 11 draws a 1px DWM outline around resizable windows even when
/// decorations are disabled. `DWMWA_COLOR_NONE` turns that outline off while
/// keeping the rounded corners.
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

/// Remove the Windows-drawn window outline and the 1px top line that winit's
/// undecorated drop shadow adds, and ask DWM for rounded window corners.
pub fn configure_main_window<H: HasWindowHandle>(
    provider: &H,
    window: Option<&std::sync::Arc<winit::window::Window>>,
) -> bool {
    let mut configured;
    if let Some(window) = window {
        use winit::platform::windows::WindowExtWindows as _;
        // Disabling the undecorated shadow removes winit's 1px top
        // non-client strip, so the client area covers the whole window.
        window.set_undecorated_shadow(false);
        // Remove the Windows 11 DWM border color/outline.
        window.set_border_color(None);
        configured = true;
    } else {
        configured = remove_system_border(provider);
    }
    configured |= apply_rounded_corners(provider);
    configured
}

fn window_hwnd<H: HasWindowHandle>(provider: &H) -> Option<HWND> {
    let handle = provider.window_handle().ok()?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return None;
    };
    Some(HWND(win32.hwnd.get() as *mut c_void))
}

/// Windows 11 draws square corners for undecorated windows by default once
/// the DWM outline/shadow is disabled; request rounded corners explicitly.
fn apply_rounded_corners<H: HasWindowHandle>(provider: &H) -> bool {
    let Some(hwnd) = window_hwnd(provider) else {
        return false;
    };
    let preference = DWMWCP_ROUND;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const _ as *const c_void,
            std::mem::size_of_val(&preference) as u32,
        )
        .is_ok()
    }
}

/// Fallback for environments where the winit window is not exposed: remove
/// the DWM outline directly through the raw HWND.
fn remove_system_border<H: HasWindowHandle>(provider: &H) -> bool {
    let Some(hwnd) = window_hwnd(provider) else {
        return false;
    };
    let color: u32 = DWMWA_COLOR_NONE;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &color as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dwm_constants_match_win32_values() {
        assert_eq!(super::DWMWA_COLOR_NONE, 0xFFFF_FFFE);
        assert_eq!(super::DWMWA_WINDOW_CORNER_PREFERENCE.0, 33);
        assert_eq!(super::DWMWCP_ROUND.0, 2);
    }
}

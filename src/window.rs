//! The window's own background. Windows paints a new window white until the picture is
//! drawn, so switching to or from full screen (a resize) flashed white between frames.
//! The class background is set to black, close to the app's own dark look.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject};
use windows::Win32::UI::WindowsAndMessaging::{GCLP_HBRBACKGROUND, SetClassLongPtrW};

/// The black stock brush's value, as the class background holds it.
fn black() -> isize {
    unsafe { GetStockObject(BLACK_BRUSH) }.0 as isize
}

/// Makes the window class's background black.
pub fn set_black_background(hwnd: HWND) {
    unsafe { SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, black()) };
}

/// The same, for the window of an eframe creation context.
pub fn black_background_of(window: &impl HasWindowHandle) {
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::Win32(w) = handle.as_raw()
    {
        set_black_background(HWND(w.hwnd.get() as *mut _));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetClassLongPtrW, WINDOW_EX_STYLE, WS_POPUP};
    use windows::core::w;

    #[test]
    fn the_window_background_becomes_black() {
        // the built-in STATIC class, in this test process only
        let hwnd = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("t"), WS_POPUP, 0, 0, 10, 10, None, None, None, None) }.unwrap();
        let before = unsafe { GetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND) } as isize;
        set_black_background(hwnd);
        let after = unsafe { GetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND) } as isize;
        unsafe { DestroyWindow(hwnd).ok() };
        assert_ne!(before, black(), "the class started with another background");
        assert_eq!(after, black());
    }
}

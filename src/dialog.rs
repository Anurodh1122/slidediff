//! The "Open" file dialog. It runs on its own thread so the app keeps drawing, and going back to
//! the app (a click anywhere on it) cancels it instead of hiding it behind the window.
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

pub struct Picking {
    pub side: usize,
    result: Receiver<Option<PathBuf>>,
    /// The app has lost the focus to the dialog.
    left: bool,
}

/// True when the app has the focus back after the dialog had taken it.
fn came_back(left: &mut bool, focused: bool) -> bool {
    *left |= !focused;
    *left && focused
}

impl Picking {
    pub fn start(side: usize, ctx: &eframe::egui::Context) -> Self {
        let (send, result) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(rfd::FileDialog::new().pick_file());
            ctx.request_repaint();
        });
        Self { side, result, left: false }
    }

    /// Call each frame. `Some(choice)` once the dialog is gone.
    pub fn poll(&mut self, focused: bool) -> Option<Option<PathBuf>> {
        if came_back(&mut self.left, focused) {
            close_dialogs();
        }
        match self.result.try_recv() {
            Ok(choice) => Some(choice),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

/// How long clicks are ignored after the dialog closes, so that the click which cancelled it does
/// not also press what is under it (such as Open).
pub const QUIET: Duration = Duration::from_millis(300);

/// Cancel every dialog this program has open.
fn close_dialogs() {
    type Hwnd = *mut core::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(each: unsafe extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
        fn GetWindowThreadProcessId(window: Hwnd, process: *mut u32) -> u32;
        fn GetClassNameW(window: Hwnd, name: *mut u16, room: i32) -> i32;
        fn PostMessageW(window: Hwnd, message: u32, w: usize, l: isize) -> i32;
    }
    unsafe extern "system" fn each(window: Hwnd, _: isize) -> i32 {
        const WM_CLOSE: u32 = 0x10;
        let mut process = 0;
        let mut name = [0u16; 16];
        // SAFETY: `window` comes from EnumWindows; both buffers are ours and their size is passed.
        unsafe {
            GetWindowThreadProcessId(window, &mut process);
            let len = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
            if process == std::process::id() && String::from_utf16_lossy(&name[..len]) == "#32770" {
                PostMessageW(window, WM_CLOSE, 0, 0);
            }
        }
        1
    }
    // SAFETY: the callback matches the signature and uses no data pointer.
    unsafe {
        EnumWindows(each, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_coming_back_from_the_dialog_cancels_it() {
        let mut left = false;
        assert!(!came_back(&mut left, true), "the dialog is not up yet");
        assert!(!came_back(&mut left, false), "the dialog has the focus");
        assert!(came_back(&mut left, true), "a click on the app");
    }

    /// Opens the real dialog for a moment, so it is run by hand:
    /// `cargo test --release -- --ignored`.
    #[test]
    #[ignore]
    fn the_real_dialog_is_cancelled() {
        let mut picking = Picking::start(0, &eframe::egui::Context::default());
        std::thread::sleep(Duration::from_millis(2000));
        assert_eq!(picking.poll(false), None, "the dialog is open");
        picking.poll(true);
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(picking.poll(true), Some(None), "cancelled");
    }
}

//! What the small file window (rf-app `nx_mini`) asks of Windows.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WS_EX_TOOLWINDOW,
};

/// The program a window belongs to.
pub fn exe_of_window(hwnd: isize) -> Option<std::path::PathBuf> {
    let mut pid = 0u32;
    // SAFETY: only asks; a window that is gone leaves the number at 0
    unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
    (pid != 0).then(|| crate::switcher::source::exe_of(pid)).flatten()
}

/// For tests: shows the window at a point of the screen (device pixels), never in front, never active, with no taskbar button. Outside
/// a GPUI update: moving a window sends it messages at once.
pub fn show_unseen(hwnd: isize, x: i32, y: i32) {
    let h = HWND(hwnd as *mut _);
    // SAFETY: a window of this thread
    unsafe {
        SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_TOOLWINDOW.0 as isize);
        let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
    }
}

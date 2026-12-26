//! Windows only: what the system is asked for directly.

use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows_sys::w;

/// Keeps the computer from falling asleep while files are on their way.
#[derive(Default)]
pub struct Awake {
    busy: bool,
}

impl Awake {
    pub fn keep(&mut self, is_busy: bool) {
        if is_busy != self.busy {
            self.busy = is_busy;
            let wish = if is_busy { ES_SYSTEM_REQUIRED } else { 0 };
            // SAFETY: it takes flags only. The wish belongs to this thread, which is the main one,
            // and ends with it.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | wish) };
        }
    }
}

/// Brings the window of the Pond that is open already to the front. False if there is none to be
/// seen. A Mac does this by itself when an app is opened twice.
pub fn show_the_other() -> bool {
    // SAFETY: both names end with a zero, and the window is only used if there is one. It may be
    // gone by then, and the calls fail.
    unsafe {
        // The class is that of all windows of GPUI, so that a folder named Pond isn't meant.
        let other = FindWindowW(w!("Zed::Window"), w!("Pond"));
        if other.is_null() {
            return false;
        }
        if IsIconic(other) != 0 {
            ShowWindow(other, SW_RESTORE);
        }
        SetForegroundWindow(other);
        true
    }
}

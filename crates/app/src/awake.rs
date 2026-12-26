//! macOS only: keeps the system from putting Pond, or the computer, to sleep at the wrong time.
//!
//! A window that is covered makes its app a candidate for App Nap, which slows its timers down, and
//! then the others would see this computer go away. So Pond tells the system that it is of use as
//! long as it runs. That costs nothing by itself. The computer may still fall asleep, except while
//! files are on their way.

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

type Activity = Retained<ProtocolObject<dyn NSObjectProtocol>>;

pub struct Awake {
    /// Against App Nap.
    here: Activity,
    /// Against the computer's sleep.
    busy: Option<Activity>,
}

impl Awake {
    pub fn new() -> Self {
        let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep;
        Self {
            here: begin(options, "Others can hand files to this computer"),
            busy: None,
        }
    }

    pub fn keep(&mut self, is_busy: bool) {
        if is_busy && self.busy.is_none() {
            let options = NSActivityOptions::UserInitiated;
            self.busy = Some(begin(options, "Files are on their way"));
        } else if !is_busy && let Some(busy) = self.busy.take() {
            end(&busy);
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.keep(false);
        end(&self.here);
    }
}

fn begin(options: NSActivityOptions, reason: &str) -> Activity {
    let reason = NSString::from_str(reason);
    NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &reason)
}

fn end(activity: &Activity) {
    // SAFETY: it came from `beginActivityWithOptions:reason:`, and is ended once.
    unsafe { NSProcessInfo::processInfo().endActivity(activity) };
}

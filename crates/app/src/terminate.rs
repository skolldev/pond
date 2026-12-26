//! macOS only: the Dock's Quit and logging out ask first too.
//!
//! Both ask `NSApplication` to terminate, and GPUI lets that through: its delegate has no
//! `applicationShouldTerminate:`. So this adds that method to GPUI's delegate class at run time. It
//! passes the wish on. While something is on its way it refuses, because the user has to be asked.
//! Otherwise it asks the system to wait for the goodbye, for a refusal would stop a logout.
//!
//! `GPUIApplicationDelegate` is a private name, kept stable by the exact `gpui` pin. Check it after
//! an upgrade: if it is gone, Pond still quits, only without asking from the Dock.

use std::ffi::CStr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};

const DELEGATE_CLASS: &CStr = c"GPUIApplicationDelegate";
/// `applicationShouldTerminate:`'s type: returns an `NSUInteger`, takes `self`, `_cmd`, sender.
const METHOD_TYPES: &CStr = c"Q@:@";
const NS_TERMINATE_CANCEL: usize = 0;
const NS_TERMINATE_NOW: usize = 1;
const NS_TERMINATE_LATER: usize = 2;

static LEAVING: AtomicBool = AtomicBool::new(false);
/// Something would be broken off.
static BUSY: AtomicBool = AtomicBool::new(false);
/// The system waits for our answer.
static WAITED_FOR: AtomicBool = AtomicBool::new(false);
static WISHES: OnceLock<async_channel::Sender<()>> = OnceLock::new();

/// Notes whether quitting would break something off.
pub fn note(is_busy: bool) {
    BUSY.store(is_busy, Ordering::Release);
}

/// From here on, terminating goes ahead. True if the system was waiting to do it, and does it now.
/// Called on the main thread, and not from within the app.
pub fn go() -> bool {
    LEAVING.store(true, Ordering::Release);
    answer(true)
}

/// The user is asked first after all.
pub fn stay() {
    answer(false);
}

fn answer(goes: bool) -> bool {
    let is_waited_for = WAITED_FOR.swap(false, Ordering::AcqRel);
    if is_waited_for {
        // SAFETY: the shared application is there as long as Pond runs, this is its main thread,
        // and the method takes one `BOOL` and returns nothing.
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, replyToApplicationShouldTerminate: goes];
        }
    }
    is_waited_for
}

extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    if LEAVING.load(Ordering::Acquire) {
        return NS_TERMINATE_NOW;
    }
    if let Some(wishes) = WISHES.get() {
        let _ = wishes.try_send(());
    }
    if BUSY.load(Ordering::Acquire) {
        return NS_TERMINATE_CANCEL;
    }
    WAITED_FOR.store(true, Ordering::Release);
    NS_TERMINATE_LATER
}

/// Tells of every wish to quit that comes from outside Pond, or `None` if that can't be known.
pub fn wishes() -> Option<async_channel::Receiver<()>> {
    let delegate = AnyClass::get(DELEGATE_CLASS)?;
    // Room for one: wishes that come before the first is heard are the same wish.
    let (wish, wishes) = async_channel::bounded(1);
    WISHES.set(wish).ok()?;
    // SAFETY: an `Imp` is called with the arguments `METHOD_TYPES` declares, which are those
    // `should_terminate` takes, and the class and strings outlive the call.
    let added = unsafe {
        let imp = std::mem::transmute::<
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize,
            Imp,
        >(should_terminate);
        class_addMethod(
            std::ptr::from_ref(delegate).cast_mut(),
            sel!(applicationShouldTerminate:),
            imp,
            METHOD_TYPES.as_ptr(),
        )
    };
    added.as_bool().then_some(wishes)
}

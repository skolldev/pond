//! What this computer says about itself.

use std::path::Path;

use crate::api::DeviceKind;

/// Asks the system's libraries directly. Its command line tools know the same, but a process for
/// each question would hold up the start, and isn't allowed in a sandbox.
#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    type Ref = *const c_void;

    const UTF8: u32 = 0x0800_0100;
    const NUMBER_I64: isize = 4;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFURLVolumeAvailableCapacityForImportantUsageKey: Ref;
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: Ref,
            path: *const c_char,
            length: isize,
            is_folder: u8,
        ) -> Ref;
        fn CFURLCopyResourcePropertyForKey(
            url: Ref,
            key: Ref,
            value: *mut Ref,
            error: *mut Ref,
        ) -> u8;
        fn CFNumberGetValue(number: Ref, kind: isize, value: *mut c_void) -> u8;
        fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
        fn CFStringGetCString(text: Ref, into: *mut c_char, size: isize, encoding: u32) -> u8;
        fn CFBooleanGetValue(boolean: Ref) -> u8;
        fn CFBooleanGetTypeID() -> usize;
        fn CFGetTypeID(object: Ref) -> usize;
        fn CFRelease(object: Ref);
    }

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCopyComputerName(store: Ref, encoding: *mut u32) -> Ref;
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOServiceMatching(class: *const c_char) -> Ref;
        fn IOServiceGetMatchingService(port: u32, matching: Ref) -> u32;
        fn IORegistryEntryCreateCFProperty(
            entry: u32,
            key: Ref,
            allocator: Ref,
            options: u32,
        ) -> Ref;
        fn IOObjectRelease(object: u32) -> i32;
    }

    /// An object that is ours to release.
    struct Owned(Ref);

    impl Owned {
        fn new(object: Ref) -> Option<Self> {
            (!object.is_null()).then_some(Self(object))
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: it isn't null, we own it, and it is released only here.
            unsafe { CFRelease(self.0) }
        }
    }

    /// What the user calls this Mac, from the settings for sharing.
    pub fn name() -> Option<String> {
        let mut text = [0; 512];
        // SAFETY: the store and the encoding may be null. `text` is as long as it is said to be.
        let is_read = unsafe {
            let name = Owned::new(SCDynamicStoreCopyComputerName(null(), null_mut()))?;
            CFStringGetCString(name.0, text.as_mut_ptr(), text.len() as isize, UTF8)
        };
        if is_read == 0 {
            return None;
        }
        // SAFETY: the call above ended the text with a zero.
        let text = unsafe { CStr::from_ptr(text.as_ptr()) };
        text.to_str().ok().map(Into::into)
    }

    pub fn is_laptop() -> bool {
        // `MacBookPro18,1` says so. Newer models are just `Mac15,11`, but have a battery.
        model().is_some_and(|model| model.contains("Book")) || has_battery()
    }

    fn model() -> Option<String> {
        let mut text = [0_u8; 128];
        let mut length = text.len();
        // SAFETY: `text` has room for `length` bytes, and nothing is set.
        let result = unsafe {
            libc::sysctlbyname(
                c"hw.model".as_ptr(),
                text.as_mut_ptr().cast(),
                &raw mut length,
                null_mut(),
                0,
            )
        };
        let model = CStr::from_bytes_until_nul(&text).ok()?;
        (result == 0).then(|| model.to_string_lossy().into_owned())
    }

    fn has_battery() -> bool {
        // SAFETY: the matching dictionary is consumed by the call that takes it, `battery` is
        // released once, and the property is read as a truth value only if it is one.
        unsafe {
            let battery =
                IOServiceGetMatchingService(0, IOServiceMatching(c"AppleSmartBattery".as_ptr()));
            if battery == 0 {
                return false;
            }
            let installed = Owned::new(CFStringCreateWithCString(
                null(),
                c"BatteryInstalled".as_ptr(),
                UTF8,
            ))
            .and_then(|key| Owned::new(IORegistryEntryCreateCFProperty(battery, key.0, null(), 0)));
            IOObjectRelease(battery);
            installed.is_some_and(|installed| {
                CFGetTypeID(installed.0) == CFBooleanGetTypeID()
                    && CFBooleanGetValue(installed.0) != 0
            })
        }
    }

    /// Room that the system would make for something the user asked for, by clearing caches and
    /// local snapshots. A Mac often has much more of it than of free blocks.
    pub fn room_to_be_made(folder: &Path) -> Option<u64> {
        let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
        let length = path.as_bytes().len() as isize;
        let mut number = null();
        let mut bytes = 0_i64;
        // SAFETY: `path` outlives the first call, and `number` is an owned number if the second
        // says that it found one.
        let is_read = unsafe {
            let url = Owned::new(CFURLCreateFromFileSystemRepresentation(
                null(),
                path.as_ptr(),
                length,
                1,
            ))?;
            let found = CFURLCopyResourcePropertyForKey(
                url.0,
                kCFURLVolumeAvailableCapacityForImportantUsageKey,
                &raw mut number,
                null_mut(),
            );
            if found == 0 {
                return None;
            }
            let number = Owned::new(number)?;
            CFNumberGetValue(number.0, NUMBER_I64, (&raw mut bytes).cast())
        };
        (is_read != 0).then(|| u64::try_from(bytes).unwrap_or(0))
    }
}

#[cfg(windows)]
mod system {
    pub use crate::on_windows::{has_battery as is_laptop, name};

    pub fn room_to_be_made(_: &std::path::Path) -> Option<u64> {
        None
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    use std::path::Path;

    pub fn name() -> Option<String> {
        let name = std::fs::read_to_string("/etc/hostname").ok()?;
        Some(name.trim().into())
    }

    pub fn is_laptop() -> bool {
        Path::new("/sys/class/power_supply/BAT0").exists()
            || Path::new("/sys/class/power_supply/BAT1").exists()
    }

    pub fn room_to_be_made(_: &Path) -> Option<u64> {
        None
    }
}

pub fn name() -> String {
    crate::names::device(&system::name().unwrap_or_else(|| "Computer".into()))
}

pub fn kind() -> DeviceKind {
    if system::is_laptop() {
        DeviceKind::Laptop
    } else {
        DeviceKind::Desktop
    }
}

/// How many bytes the disk under `folder` can take, or `None` if it doesn't say.
pub fn room(folder: &Path) -> Option<u64> {
    let free = free_blocks(folder)?;
    Some(system::room_to_be_made(folder).unwrap_or(0).max(free))
}

/// Which disk `folder` is on: a number that only this disk has.
#[cfg(unix)]
pub fn disk(folder: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(folder.metadata().ok()?.dev())
}

#[cfg(windows)]
pub use crate::on_windows::disk;

#[cfg(unix)]
fn free_blocks(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a C string, and `stats` is read only after the call has filled it.
    let stats = unsafe {
        if libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) != 0 {
            return None;
        }
        stats.assume_init()
    };
    #[allow(
        clippy::unnecessary_cast,
        reason = "the fields differ in size between systems"
    )]
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(windows)]
use crate::on_windows::free as free_blocks;

#[cfg(test)]
mod tests {
    #[test]
    fn this_computer_has_a_name_and_some_room() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!super::name().is_empty());
        println!(
            "{:?}, {:?}, {:?}",
            super::name(),
            super::kind(),
            super::room(dir.path())
        );
        assert!(super::room(dir.path()).unwrap() > 1 << 20);
        assert_eq!(super::room(&dir.path().join("missing")), None);
    }
}

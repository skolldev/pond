//! What Windows is asked directly, because the standard library doesn't.

use std::fs::{File, OpenOptions};
use std::io;
use std::net::TcpStream;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, AsRawSocket};
use std::path::Path;
use std::thread;
use std::time::Duration;

use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwMgr, NET_FW_IP_PROTOCOL_TCP, NET_FW_IP_VERSION_V4, NetFwMgr,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
};
use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOL_SOCKET, setsockopt};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_HIDDEN, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES, GetDiskFreeSpaceExW, GetFileInformationByHandle,
    MoveFileExW, SetFileAttributesW,
};
use windows_sys::Win32::System::IO::CancelIoEx;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::SystemInformation::{
    ComputerNamePhysicalDnsHostname, GetComputerNameExW,
};

/// How often, and how long apart, something is tried again that another program holds on to.
const TRIES: u32 = 30;
const BETWEEN: Duration = Duration::from_millis(50);

/// The name as its user wrote it. `COMPUTERNAME` is in capitals and cut to 15 letters.
pub fn name() -> Option<String> {
    let mut text = [0_u16; 256];
    let mut length = text.len() as u32;
    // SAFETY: `text` has room for `length` letters, which the call sets to how many it wrote.
    let is_read = unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            text.as_mut_ptr(),
            &raw mut length,
        )
    };
    let text = text.get(..length as usize)?;
    (is_read != 0 && !text.is_empty()).then(|| String::from_utf16_lossy(text))
}

/// Whether there is a battery. One in a mains backup counts too, and that is no harm.
pub fn has_battery() -> bool {
    const NONE: u8 = 128;
    const UNKNOWN: u8 = 255;
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: the call only fills `status`.
    let is_read = unsafe { GetSystemPowerStatus(&raw mut status) } != 0;
    is_read && status.BatteryFlag != UNKNOWN && status.BatteryFlag & NONE == 0
}

/// How many bytes this user can still write under `folder`.
pub fn free(folder: &Path) -> Option<u64> {
    let folder = wide(folder).ok()?;
    let mut free = 0;
    // SAFETY: `folder` ends with a zero, and what isn't asked for may be null.
    let is_read = unsafe {
        GetDiskFreeSpaceExW(
            folder.as_ptr(),
            &raw mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (is_read != 0).then_some(free)
}

/// The number of the disk that `folder` is on.
pub fn disk(folder: &Path) -> Option<u64> {
    let folder = open_folder(folder, FILE_READ_ATTRIBUTES).ok()?;
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open, and the call only fills `about`.
    let is_read = unsafe { GetFileInformationByHandle(folder.as_raw_handle(), &raw mut about) };
    (is_read != 0).then_some(u64::from(about.dwVolumeSerialNumber))
}

/// A folder whose dates can be set.
pub fn folder_to_date(path: &Path) -> io::Result<File> {
    open_folder(path, FILE_WRITE_ATTRIBUTES)
}

fn open_folder(path: &Path, access: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// A leading dot hides nothing here.
pub fn hide(path: &Path) {
    if let Ok(path) = wide(path) {
        // SAFETY: `path` ends with a zero. If it fails, the folder can be seen, and that is all.
        unsafe { SetFileAttributesW(path.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
    }
}

/// Renames in one step, and fails if something has the new name.
pub fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    patiently(|| {
        // SAFETY: both end with a zero and outlive the call. Without a flag nothing is replaced.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}

/// Does it again for a while if another program is in the way. Virus scanners and the search index
/// open every new file for a moment, and nothing over it can be renamed or deleted meanwhile.
pub fn patiently<T>(mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 1;
    loop {
        match act() {
            Err(error) if tries < TRIES && is_held(&error) => {
                tries += 1;
                thread::sleep(BETWEEN);
            }
            result => return result,
        }
    }
}

fn is_held(error: &io::Error) -> bool {
    let held = [
        ERROR_ACCESS_DENIED,
        ERROR_SHARING_VIOLATION,
        ERROR_LOCK_VIOLATION,
    ];
    let code = error.raw_os_error().map(|code| code as u32);
    code.is_some_and(|code| held.contains(&code))
}

/// Keeps every other program off the port that `socket` is going to have. Without this, one that
/// listens for IPv4 can have the port of another that listens for both, and gets its calls.
pub fn share_with_nobody(socket: &socket2::Socket) -> io::Result<()> {
    let yes = 1_i32;
    // SAFETY: the socket is open, and `yes` is as long as it is said to be.
    let result = unsafe {
        setsockopt(
            socket.as_raw_socket() as _,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&raw const yes).cast(),
            size_of_val(&yes) as i32,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Wakes every thread that reads from or writes to a connection which was shut down. Windows only
/// fails what they try after that, and would leave them waiting for a network that is gone.
pub fn stop_waiting(tcp: &TcpStream) {
    // SAFETY: the socket is open, and without an `OVERLAPPED` all that is under way is meant.
    unsafe { CancelIoEx(tcp.as_raw_socket() as _, std::ptr::null()) };
}

/// Marks a file as one that came from somewhere else, so that Windows checks it before it is run.
/// Disks that can't hold the mark go without, as with a download.
pub fn mark(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

/// Whether the firewall of Windows lets others call this program at `port`, on the network that the
/// computer is on now. `None` if it doesn't say, as when another firewall has taken its place.
///
/// A call to our own address wouldn't tell: Windows never holds that one up.
pub fn lets_callers_in(port: u16) -> Option<bool> {
    let program = BSTR::from(std::env::current_exe().ok()?.to_str()?);
    // SAFETY: COM is started for this thread, and ended only if that worked, after everything that
    // came from it is gone. The two answers are empty until the call has filled them.
    unsafe {
        let started = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let allowed = || -> windows::core::Result<bool> {
            let firewall: INetFwMgr = CoCreateInstance(&NetFwMgr, None, CLSCTX_INPROC_SERVER)?;
            let (mut allowed, mut restricted) = (VARIANT::default(), VARIANT::default());
            firewall.IsPortAllowed(
                &program,
                NET_FW_IP_VERSION_V4,
                i32::from(port),
                &BSTR::new(),
                NET_FW_IP_PROTOCOL_TCP,
                &raw mut allowed,
                &raw mut restricted,
            )?;
            bool::try_from(&allowed)
        };
        let allowed = allowed().ok();
        if started {
            CoUninitialize();
        }
        allowed
    }
}

/// A path for the system, ending with a zero, in the form that may be longer than 260 letters. The
/// standard library does the same for its own calls.
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let path = std::path::absolute(path)?;
    let letters: Vec<u16> = path.as_os_str().encode_wide().collect();
    if letters.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let text = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    let (start, rest) =
        if letters.starts_with(&text(r"\\?\")) || letters.starts_with(&text(r"\\.\")) {
            (Vec::new(), &letters[..])
        } else if letters.starts_with(&text(r"\\")) {
            (text(r"\\?\UNC\"), &letters[2..])
        } else {
            (text(r"\\?\"), &letters[..])
        };
    Ok(start
        .into_iter()
        .chain(rest.iter().copied())
        .chain([0])
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_may_be_long_and_on_other_computers() {
        let as_text = |path: &str| {
            let wide = wide(Path::new(path)).unwrap();
            assert_eq!(wide.last(), Some(&0));
            String::from_utf16(&wide[..wide.len() - 1]).unwrap()
        };
        assert_eq!(as_text(r"C:\a\b"), r"\\?\C:\a\b");
        assert_eq!(as_text(r"C:/a/b"), r"\\?\C:\a\b");
        assert_eq!(as_text(r"\\nas\share\b"), r"\\?\UNC\nas\share\b");
        assert_eq!(as_text(r"\\?\C:\a"), r"\\?\C:\a");
        assert!(wide(Path::new("C:\\a\0b")).is_err());
    }

    #[test]
    fn the_disk_says_which_it_is_and_what_room_it_has() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free(dir.path()).unwrap() > 1 << 20);
        assert!(disk(dir.path()).is_some());
        assert_eq!(disk(dir.path()), disk(&std::env::temp_dir()));
        assert!(free(&dir.path().join("nowhere")).is_none());
        assert!(name().is_some_and(|name| !name.contains('\0')));
    }

    #[test]
    fn what_another_program_holds_for_a_moment_is_renamed_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("folder")).unwrap();
        std::fs::write(at("folder/in"), "in").unwrap();
        // Held as a scanner does that lets nobody delete what it reads.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(at("folder/in"))
            .unwrap();
        let scanner = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        rename_exclusive(&at("folder"), &at("there")).unwrap();
        scanner.join().unwrap();
        assert_eq!(std::fs::read(at("there/in")).unwrap(), b"in");
    }
}

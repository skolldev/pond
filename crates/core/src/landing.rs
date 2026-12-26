//! Putting received files down: hidden until all of them are there, and never over another.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::api::Failure;
use crate::batch::{Batch, Part};
use crate::device;
use crate::manifest::{Entry, Manifest};
use crate::many;
use crate::names;
use crate::wire::Point;

/// How many names are tried for one item: `photo 2.jpg`, `photo 3.jpg` and so on.
const NAMES: usize = 10_000;

/// Why files stop coming in.
#[derive(Debug)]
pub enum Fault {
    /// The sender did what no honest one does.
    Broke(&'static str),
    Failed(Failure),
}

/// The received part of a transfer. It outlives a connection, and the next one carries on here.
pub struct Landing {
    pub check: Check,
    pub disk: Disk,
}

impl Landing {
    /// Prepares a place for the files in `folder`, which has to be there and to have the room.
    pub fn begin(folder: &Path, staging: &Path, manifest: Arc<Manifest>) -> Result<Self, Failure> {
        if !folder.is_dir() {
            return Err(Failure::CantWrite);
        }
        let disk = Disk {
            folder: folder.into(),
            staging: staging.into(),
            manifest: manifest.clone(),
            file: 0,
            open: None,
        };
        // If this fails, whatever is there isn't ours to clear.
        make_private_dir(staging).map_err(|error| disk.failure(&error))?;
        disk.make_folders().map_err(|error| {
            let failure = disk.failure(&error);
            disk.clear();
            failure
        })?;
        Ok(Self {
            check: Check {
                manifest,
                point: Point::default(),
                hasher: blake3::Hasher::new(),
            },
            disk,
        })
    }

    pub fn is_whole(&self) -> bool {
        self.check.point.file as usize == self.check.manifest.files.len()
    }
}

/// Watches that exactly the announced bytes come, and that they are the right ones.
pub struct Check {
    manifest: Arc<Manifest>,
    pub point: Point,
    hasher: blake3::Hasher,
}

impl Check {
    pub fn batch(&mut self, batch: &Batch) -> Result<(), Fault> {
        for (part, bytes) in batch.pieces() {
            let entry = self
                .manifest
                .file(self.point.file)
                .ok_or(Fault::Broke("more files than were announced"))?;
            if let Part::End(hash) = part {
                if self.point.held != entry.size {
                    return Err(Fault::Broke("a file that is too short"));
                }
                if self.hasher.finalize() != blake3::Hash::from_bytes(*hash) {
                    return Err(Fault::Failed(Failure::Changed {
                        name: entry.name.clone(),
                    }));
                }
                self.hasher.reset();
                self.point = Point {
                    file: self.point.file + 1,
                    held: 0,
                };
            } else {
                if bytes.len() as u64 > entry.size - self.point.held {
                    return Err(Fault::Broke("a file that is too long"));
                }
                self.hasher.update(bytes);
                self.point.held += bytes.len() as u64;
            }
        }
        Ok(())
    }
}

/// Writes what was checked.
pub struct Disk {
    folder: PathBuf,
    staging: PathBuf,
    manifest: Arc<Manifest>,
    /// Which file comes next, or is open.
    file: u32,
    open: Option<File>,
}

impl Disk {
    fn make_folders(&self) -> io::Result<()> {
        for (index, entry) in self.manifest.entries.iter().enumerate() {
            if entry.folder {
                fs::create_dir(self.manifest.path(&self.staging, index as u32))?;
            }
        }
        Ok(())
    }

    /// Writes these batches, one after the other. `wrote` hears of every stretch of bytes that is
    /// on the disk.
    pub fn batches(
        &mut self,
        batches: &[Batch],
        wrote: impl Fn(u64) + Sync,
    ) -> Result<(), Failure> {
        let pieces: Vec<_> = batches.iter().flat_map(Batch::pieces).collect();
        let mut rest = &pieces[..];
        while let Some((&(part, bytes), after)) = rest.split_first() {
            let small = if self.open.is_none() {
                whole_files(rest)
            } else {
                Vec::new()
            };
            if small.len() < many::FEW {
                self.part(part, bytes)
                    .map_err(|error| self.failure(&error))?;
                wrote(bytes.len() as u64);
                rest = after;
                continue;
            }
            many::all(small.len(), |index| {
                let mut file = self.create(self.file + index as u32)?;
                file.write_all(small[index])?;
                self.finish_file(&file, self.file + index as u32)?;
                wrote(small[index].len() as u64);
                Ok(())
            })
            .map_err(|error| self.failure(&error))?;
            self.file += small.len() as u32;
            let parts: usize = small
                .iter()
                .map(|bytes| 1 + usize::from(!bytes.is_empty()))
                .sum();
            rest = &rest[parts..];
        }
        Ok(())
    }

    fn entry(&self, file: u32) -> &Entry {
        &self.manifest.entries[self.manifest.files[file as usize] as usize]
    }

    fn part(&mut self, part: &Part, bytes: &[u8]) -> io::Result<()> {
        let mut file = match self.open.take() {
            Some(file) => file,
            None => self.create(self.file)?,
        };
        if let Part::End(_) = part {
            self.finish_file(&file, self.file)?;
            self.file += 1;
        } else {
            file.write_all(bytes)?;
            self.open = Some(file);
        }
        Ok(())
    }

    fn create(&self, file: u32) -> io::Result<File> {
        let entry = self.manifest.files[file as usize];
        // Never through a link, and never over anything.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.manifest.path(&self.staging, entry))
    }

    fn failure(&self, error: &io::Error) -> Failure {
        if matches!(
            error.kind(),
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded
        ) {
            Failure::NoRoom {
                needed: self.manifest.total,
                free: device::room(&self.folder).unwrap_or(0),
            }
        } else {
            Failure::CantWrite
        }
    }

    /// Gives everything its real name, and says where it is. Either all of it or nothing.
    pub fn place(&mut self) -> Result<Vec<PathBuf>, Failure> {
        // From the inside out, because writing in a folder changes its time.
        for (index, entry) in self.manifest.entries.iter().enumerate().rev() {
            if entry.folder {
                let path = self.manifest.path(&self.staging, index as u32);
                quarantine_path(&path);
                if let (Ok(folder), Some(time)) = (folder_to_date(&path), entry.modified.time()) {
                    let _ = folder.set_modified(time);
                }
            }
        }
        let mut placed: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (_, entry) in self.manifest.top() {
            let from = self.staging.join(&entry.name);
            match place_one(&from, &self.folder, entry) {
                Ok(to) => placed.push((from, to)),
                Err(error) => {
                    for (from, to) in placed.iter().rev() {
                        let _ = fs::rename(to, from);
                    }
                    return Err(self.failure(&error));
                }
            }
        }
        self.clear();
        Ok(placed.into_iter().map(|(_, to)| to).collect())
    }

    /// Takes away what never got its name.
    pub fn clear(&self) {
        #[cfg(windows)]
        let _ = crate::on_windows::patiently(|| fs::remove_dir_all(&self.staging));
        #[cfg(not(windows))]
        let _ = fs::remove_dir_all(&self.staging);
    }

    fn finish_file(&self, file: &File, number: u32) -> io::Result<()> {
        // A second stream of the file is only reached by its path. It is written before the date is
        // set, which it would change.
        #[cfg(windows)]
        crate::on_windows::mark(
            &self
                .manifest
                .path(&self.staging, self.manifest.files[number as usize]),
        );
        finish_file(file, self.entry(number))
    }
}

#[cfg(windows)]
use crate::on_windows::folder_to_date;

#[cfg(not(windows))]
fn folder_to_date(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// The contents of the files that begin and end right here, up to the first that doesn't.
fn whole_files<'a>(mut pieces: &[(&Part, &'a [u8])]) -> Vec<&'a [u8]> {
    let mut files = Vec::new();
    loop {
        match pieces {
            [(Part::End(_), _), rest @ ..] => {
                files.push(&[][..]);
                pieces = rest;
            }
            [(Part::Bytes(_), bytes), (Part::End(_), _), rest @ ..] if !bytes.is_empty() => {
                files.push(bytes);
                pieces = rest;
            }
            _ => return files,
        }
    }
}

fn finish_file(file: &File, entry: &Entry) -> io::Result<()> {
    quarantine(file);
    #[cfg(unix)]
    if entry.executable {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata()?.permissions().mode();
        // For everybody who may read it.
        file.set_permissions(fs::Permissions::from_mode(mode | (mode & 0o444) >> 2))?;
    }
    if let Some(time) = entry.modified.time() {
        // Not every disk can hold every time, and the file is worth more than its date.
        let _ = file.set_modified(time);
    }
    Ok(())
}

fn place_one(from: &Path, folder: &Path, entry: &Entry) -> io::Result<PathBuf> {
    for number in 1..NAMES {
        let to = folder.join(match number {
            1 => entry.name.clone(),
            _ => names::numbered(&entry.name, number, entry.folder),
        });
        match rename_new(from, &to, entry.folder) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
            Ok(()) => return Ok(to),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Renames, but fails if something has the new name: one step, so nothing can come in between.
fn rename_new(from: &Path, to: &Path, folder: bool) -> io::Result<()> {
    match rename_exclusive(from, to) {
        Err(error) if error.kind() == ErrorKind::Unsupported => rename_onto_ours(from, to, folder),
        // Some network disks don't know the call, and say so in this way.
        Err(error) if error.kind() == ErrorKind::InvalidInput => rename_onto_ours(from, to, folder),
        result => result,
    }
}

#[cfg(target_os = "macos")]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are C strings that outlive the call.
    check(unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) })
}

#[cfg(target_os = "linux")]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are C strings that outlive the call.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    check(result as libc::c_int)
}

#[cfg(windows)]
use crate::on_windows::rename_exclusive;

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn rename_exclusive(_: &Path, _: &Path) -> io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn check(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Takes the name with something empty of our own, which fails if it is taken, and then replaces
/// that.
fn rename_onto_ours(from: &Path, to: &Path, folder: bool) -> io::Result<()> {
    if folder {
        fs::create_dir(to)?;
        #[cfg(windows)]
        fs::remove_dir(to)?;
    } else {
        File::create_new(to).map_err(|error| {
            // Windows says so of a folder that has the name.
            if error.kind() == ErrorKind::PermissionDenied && to.is_dir() {
                ErrorKind::AlreadyExists.into()
            } else {
                error
            }
        })?;
    }
    fs::rename(from, to).inspect_err(|_| {
        let _ = if folder {
            fs::remove_dir(to)
        } else {
            fs::remove_file(to)
        };
    })
}

/// For us only, and out of sight.
#[cfg(unix)]
fn make_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Whoever may look into the folder may look into this one too, but doesn't see it.
#[cfg(not(unix))]
fn make_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)?;
    #[cfg(windows)]
    crate::on_windows::hide(path);
    Ok(())
}

#[cfg(unix)]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

/// Marks a file as one that came from somewhere else, so that macOS checks it before it is run.
/// Disks that can't hold the mark go without, as with a download.
#[cfg(target_os = "macos")]
fn quarantine(file: &File) {
    use std::os::fd::AsRawFd;
    let mark = quarantine_mark();
    // SAFETY: the descriptor is open, and the name and value outlive the call.
    unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            c"com.apple.quarantine".as_ptr(),
            mark.as_ptr().cast(),
            mark.len(),
            0,
            0,
        );
    }
}

#[cfg(target_os = "macos")]
fn quarantine_path(path: &Path) {
    if let Ok(file) = File::open(path) {
        quarantine(&file);
    }
}

/// Flags as browsers set them, the time in hex, and who fetched it.
#[cfg(target_os = "macos")]
fn quarantine_mark() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("0083;{:08x};Pond;", now.as_secs())
}

#[cfg(not(target_os = "macos"))]
fn quarantine(_: &File) {}

#[cfg(not(target_os = "macos"))]
fn quarantine_path(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Modified;

    #[test]
    fn what_fails_halfway_is_cleared_and_what_was_there_before_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join(".pond-x");
        let folder = |name: &str| Entry {
            parent: None,
            name: name.into(),
            folder: true,
            size: 0,
            modified: Modified::default(),
            executable: false,
        };
        // Two of one name, as when a disk takes two names for one that we don't.
        let clashing = Manifest {
            entries: vec![folder("one"), folder("one")],
            ..Manifest::default()
        };
        let begin = |manifest| Landing::begin(dir.path(), &staging, Arc::new(manifest)).err();
        assert_eq!(begin(clashing), Some(Failure::CantWrite));
        assert!(!staging.exists());
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("theirs"), "x").unwrap();
        assert_eq!(begin(Manifest::default()), Some(Failure::CantWrite));
        assert!(staging.join("theirs").exists());
    }

    /// Both ways to rename, since only one of them is used on a given disk.
    #[test]
    fn a_rename_never_replaces_anything() {
        type Rename = fn(&Path, &Path, bool) -> io::Result<()>;
        for (way, rename) in [
            ("exclusive", rename_new as Rename),
            ("onto ours", rename_onto_ours as Rename),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let at = |name: &str| dir.path().join(name);
            fs::write(at("new"), "new").unwrap();
            fs::write(at("old"), "old").unwrap();
            fs::create_dir(at("folder")).unwrap();
            fs::write(at("folder/in"), "in").unwrap();
            fs::create_dir(at("empty")).unwrap();
            for (from, to, folder) in [
                ("new", "old", false),
                ("new", "empty", false),
                ("folder", "old", true),
                ("folder", "empty", true),
            ] {
                let error = rename(&at(from), &at(to), folder).unwrap_err();
                assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{way}: {from} {to}");
            }
            assert_eq!(fs::read(at("old")).unwrap(), b"old");
            rename(&at("new"), &at("new 2"), false).unwrap();
            rename(&at("folder"), &at("folder 2"), true).unwrap();
            assert_eq!(fs::read(at("new 2")).unwrap(), b"new");
            assert_eq!(fs::read(at("folder 2/in")).unwrap(), b"in");
        }
    }
}

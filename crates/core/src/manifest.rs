//! What is in an offer: every file and folder, by name and size.
//!
//! Each entry names the folder that it is in, which must have come before it, and itself. So a
//! path is only ever a chain of single names, each of them checked.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{Contents, Failure, TransferId};
use crate::names;
use crate::wire::Take;

/// The most entries in an offer.
const MOST: usize = 200_000;
/// The most bytes in an offer.
const MOST_BYTES: usize = 64 << 20;
/// The most folders inside each other.
const DEEPEST: u16 = 100;
/// The length of an entry without its name.
const HEAD: usize = 1 + 4 + 8 + 8 + 4 + 2;

const FOLDER: u8 = 1;
const EXECUTABLE: u8 = 2;

/// When a file was last changed: seconds since 1970, and nanoseconds after that.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modified(pub i64, pub u32);

impl Modified {
    pub fn of(metadata: &Metadata) -> Self {
        let Ok(time) = metadata.modified() else {
            return Self::default();
        };
        match time.duration_since(UNIX_EPOCH) {
            Ok(after) => Self(after.as_secs() as i64, after.subsec_nanos()),
            // Before 1970 the nanoseconds still count forwards.
            Err(before) => {
                let before = before.duration();
                match before.subsec_nanos() {
                    0 => Self(-(before.as_secs() as i64), 0),
                    nanos => Self(-(before.as_secs() as i64) - 1, 1_000_000_000 - nanos),
                }
            }
        }
    }

    pub fn time(self) -> Option<SystemTime> {
        let seconds = Duration::from_secs(self.0.unsigned_abs());
        let whole = if self.0 < 0 {
            UNIX_EPOCH.checked_sub(seconds)
        } else {
            UNIX_EPOCH.checked_add(seconds)
        };
        whole?.checked_add(Duration::from_nanos(self.1.into()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The folder that it is in, or `None` at the top.
    pub parent: Option<u32>,
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: Modified,
    pub executable: bool,
}

/// Every entry, folders before what is in them. Files are sent in this order.
#[derive(Debug, Default)]
pub struct Manifest {
    pub entries: Vec<Entry>,
    /// Which entries are files.
    pub files: Vec<u32>,
    pub total: u64,
}

impl Manifest {
    fn push(&mut self, entry: Entry) -> u32 {
        let index = self.entries.len() as u32;
        if !entry.folder {
            self.files.push(index);
            self.total = self.total.saturating_add(entry.size);
        }
        self.entries.push(entry);
        index
    }

    pub fn file(&self, file: u32) -> Option<&Entry> {
        let entry = *self.files.get(file as usize)?;
        self.entries.get(entry as usize)
    }

    pub fn top(&self) -> impl DoubleEndedIterator<Item = (usize, &Entry)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.parent.is_none())
    }

    pub fn contents(&self) -> Contents {
        Contents {
            names: self
                .top()
                .take(8)
                .map(|(_, entry)| names::clean(&entry.name))
                .collect(),
            items: self.top().count(),
            files: self.files.len(),
            folders: self.top().filter(|(_, entry)| entry.folder).count(),
            bytes: self.total,
        }
    }

    /// The path of an entry below `base`.
    pub fn path(&self, base: &Path, entry: u32) -> PathBuf {
        let mut names = Vec::new();
        let mut next = Some(entry);
        while let Some(index) = next {
            let entry = &self.entries[index as usize];
            names.push(entry.name.as_str());
            next = entry.parent;
        }
        let mut path = base.to_path_buf();
        path.extend(names.iter().rev());
        path
    }

    pub fn bytes(&self, transfer: TransferId) -> Vec<u8> {
        let mut out = transfer.0.to_vec();
        for entry in &self.entries {
            let flags = if entry.folder { FOLDER } else { 0 }
                | if entry.executable { EXECUTABLE } else { 0 };
            out.push(flags);
            out.extend(entry.parent.map_or(0, |parent| parent + 1).to_be_bytes());
            out.extend(entry.size.to_be_bytes());
            out.extend(entry.modified.0.to_be_bytes());
            out.extend(entry.modified.1.to_be_bytes());
            out.extend((entry.name.len() as u16).to_be_bytes());
            out.extend(entry.name.as_bytes());
        }
        out
    }
}

/// Our own files, measured up for sending.
#[derive(Debug, Default)]
pub struct Load {
    pub manifest: Manifest,
    /// Where each top-level entry is on this disk.
    tops: HashMap<u32, PathBuf>,
    /// Names that aren't Unicode, as this disk has them.
    odd: HashMap<u32, OsString>,
}

impl Load {
    /// Looks at everything below `paths`. Links and things that aren't files, such as sockets, are
    /// left out. `stop` is asked now and then.
    pub fn measure(paths: &[PathBuf], stop: impl Fn() -> bool) -> Result<Self, Failure> {
        let mut load = Self::default();
        let mut bytes = 0;
        let mut taken = HashSet::new();
        let mut picked = HashSet::new();
        let mut folders = Vec::new();
        for path in paths {
            if !picked.insert(path) {
                continue;
            }
            let shown = || Failure::CantRead {
                name: shown_name(path),
            };
            let metadata = fs::symlink_metadata(path).map_err(|_| shown())?;
            // `.` and `..` have no name of their own.
            let real = match path.file_name() {
                Some(_) => path.clone(),
                None => fs::canonicalize(path).map_err(|_| shown())?,
            };
            let name = real.file_name().ok_or_else(shown)?.to_string_lossy();
            // Two things from different places can have one name.
            let is_folder = metadata.is_dir();
            let name = (1..)
                .map(|number| match number {
                    1 => name.to_string(),
                    _ => names::numbered(&name, number, is_folder),
                })
                .find(|name| !taken.contains(&names::folded(name)))
                .expect("one of endlessly many names is free");
            let folded = names::folded(&name);
            if let Some(index) = load.add(None, &real, name, &metadata, &mut bytes)? {
                taken.insert(folded);
                load.tops.insert(index, real.clone());
                if is_folder {
                    folders.push((index, real));
                }
            }
        }
        while let Some((parent, path)) = folders.pop() {
            let shown = || Failure::CantRead {
                name: shown_name(&path),
            };
            let mut inside = fs::read_dir(&path)
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|_| shown())?;
            inside.sort_by_key(fs::DirEntry::file_name);
            for item in inside {
                if stop() {
                    return Err(Failure::Other("Stopped".into()));
                }
                let path = item.path();
                // Asked of the file itself. On Windows a listing knows sizes and dates that may be
                // out of date.
                let metadata = fs::symlink_metadata(&path).map_err(|_| Failure::CantRead {
                    name: shown_name(&path),
                })?;
                let name = item.file_name();
                let text = name.to_string_lossy().into_owned();
                let is_odd = name != OsStr::new(&text);
                let Some(index) = load.add(Some(parent), &path, text, &metadata, &mut bytes)?
                else {
                    continue;
                };
                if is_odd {
                    load.odd.insert(index, name);
                }
                if metadata.is_dir() {
                    folders.push((index, path));
                }
            }
        }
        if load.manifest.entries.is_empty() {
            return Err(Failure::Nothing);
        }
        Ok(load)
    }

    fn add(
        &mut self,
        parent: Option<u32>,
        path: &Path,
        name: String,
        metadata: &Metadata,
        bytes: &mut usize,
    ) -> Result<Option<u32>, Failure> {
        let folder = metadata.is_dir();
        if !folder && !metadata.is_file() {
            return Ok(None);
        }
        if !folder && !can_read(path) {
            return Err(Failure::CantRead {
                name: shown_name(path),
            });
        }
        *bytes += HEAD + name.len();
        if self.manifest.entries.len() == MOST || *bytes > MOST_BYTES - 16 {
            return Err(Failure::Other(format!("More than {MOST} files")));
        }
        Ok(Some(self.manifest.push(Entry {
            parent,
            name,
            folder,
            size: if folder { 0 } else { metadata.len() },
            modified: Modified::of(metadata),
            executable: !folder && is_executable(metadata),
        })))
    }

    /// Where an entry is on this disk.
    pub fn path(&self, entry: u32) -> PathBuf {
        let mut names: Vec<&OsStr> = Vec::new();
        let mut index = entry;
        let mut path = loop {
            if let Some(top) = self.tops.get(&index) {
                break top.clone();
            }
            let entry = &self.manifest.entries[index as usize];
            names.push(match self.odd.get(&index) {
                Some(odd) => odd,
                None => entry.name.as_ref(),
            });
            index = entry.parent.expect("every top-level entry has its path");
        };
        path.extend(names.iter().rev());
        path
    }
}

fn shown_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    names::clean(&name.to_string_lossy())
}

#[cfg(unix)]
fn is_executable(metadata: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o100 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &Metadata) -> bool {
    false
}

/// Asked before anybody is bothered with an offer that can't be kept.
#[cfg(unix)]
fn can_read(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a C string that outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::R_OK) == 0 }
}

#[cfg(not(unix))]
fn can_read(path: &Path) -> bool {
    std::fs::File::open(path).is_ok()
}

/// An offer that no honest sender would make.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str);

/// An offer as it comes in, piece by piece. Nothing is set aside for what is only announced, and
/// the names come out as they will be written.
#[derive(Default)]
pub struct Incoming {
    transfer: Option<TransferId>,
    manifest: Manifest,
    /// How deep each entry is.
    depths: Vec<u16>,
    /// The start of an entry whose end is still to come.
    rest: Vec<u8>,
    bytes: usize,
    hasher: blake3::Hasher,
    sent_names: HashSet<(Option<u32>, String)>,
    /// The names used in each folder, folded.
    used: HashSet<(Option<u32>, String)>,
    /// The number to try next, for each series of names in each folder.
    numbers: HashMap<(Option<u32>, String), usize>,
}

/// A whole offer.
#[derive(Debug)]
pub struct Offer {
    pub transfer: TransferId,
    pub manifest: Manifest,
    /// Tells whether a second offer is the same one.
    pub digest: blake3::Hash,
}

impl Incoming {
    pub fn more(&mut self, part: &[u8]) -> Result<(), Refused> {
        self.bytes += part.len();
        if self.bytes > MOST_BYTES {
            return Err(Refused("an offer that is too long"));
        }
        self.hasher.update(part);
        self.rest.extend_from_slice(part);
        let rest = std::mem::take(&mut self.rest);
        let mut take = Take(&rest);
        if self.transfer.is_none() {
            let Some(id) = take.array() else {
                self.rest = rest;
                return Ok(());
            };
            self.transfer = Some(TransferId(id));
        }
        loop {
            let before = take.0;
            if !self.entry(&mut take)? {
                self.rest = before.to_vec();
                return Ok(());
            }
        }
    }

    /// Reads one entry. False if it isn't all there yet.
    fn entry(&mut self, take: &mut Take) -> Result<bool, Refused> {
        let Some(head) = take.array::<HEAD>() else {
            return Ok(false);
        };
        let mut head = Take(&head);
        let mut fields = || {
            Some((
                head.array::<1>()?[0],
                u32::from_be_bytes(head.array()?),
                u64::from_be_bytes(head.array()?),
                i64::from_be_bytes(head.array()?),
                u32::from_be_bytes(head.array()?),
                u16::from_be_bytes(head.array()?),
            ))
        };
        let (flags, parent, size, seconds, nanos, length) =
            fields().ok_or(Refused("an entry that is too short"))?;
        if usize::from(length) > names::LONGEST_ON_WIRE {
            return Err(Refused("a name that is too long"));
        }
        let Some(name) = take.slice(length.into()) else {
            return Ok(false);
        };
        let name = std::str::from_utf8(name).map_err(|_| Refused("a name that isn't text"))?;
        let folder = flags & FOLDER != 0;
        if flags & !(FOLDER | EXECUTABLE) != 0 || nanos >= 1_000_000_000 || (folder && size != 0) {
            return Err(Refused("an entry that makes no sense"));
        }
        if self.manifest.entries.len() == MOST {
            return Err(Refused("too many files"));
        }
        if self
            .manifest
            .total
            .checked_add(size)
            .is_none_or(|total| total > i64::MAX as u64)
        {
            return Err(Refused("more bytes than there are"));
        }
        let parent = parent.checked_sub(1);
        let depth = match parent {
            None => 0,
            Some(parent) => {
                let is_folder = |entry: &Entry| entry.folder;
                if !self
                    .manifest
                    .entries
                    .get(parent as usize)
                    .is_some_and(is_folder)
                {
                    return Err(Refused("a file in a folder that isn't there"));
                }
                self.depths[parent as usize] + 1
            }
        };
        if depth > DEEPEST {
            return Err(Refused("folders that are too deep"));
        }
        if !self.sent_names.insert((parent, name.into())) {
            return Err(Refused("the same name twice"));
        }
        let name = names::landing(name).ok_or(Refused("a name that leaves its folder"))?;
        let name = self.free_name(parent, name, folder);
        self.depths.push(depth);
        self.manifest.push(Entry {
            parent,
            name,
            folder,
            size,
            modified: Modified(seconds, nanos),
            executable: flags & EXECUTABLE != 0,
        });
        Ok(true)
    }

    /// Two names that differ for the sender can be the same here, once cleaned or on a disk that
    /// ignores case. Both files are kept.
    fn free_name(&mut self, parent: Option<u32>, name: String, folder: bool) -> String {
        if self.used.insert((parent, names::folded(&name))) {
            return name;
        }
        let series = (parent, names::series(&name, folder));
        let number = self.numbers.entry(series).or_insert(2);
        loop {
            let next = names::numbered(&name, *number, folder);
            *number += 1;
            if self.used.insert((parent, names::folded(&next))) {
                return next;
            }
        }
    }

    pub fn finish(self) -> Result<Offer, Refused> {
        if !self.rest.is_empty() || self.manifest.entries.is_empty() {
            return Err(Refused("an offer that stops halfway"));
        }
        Ok(Offer {
            transfer: self.transfer.ok_or(Refused("an offer without an id"))?,
            manifest: self.manifest,
            digest: self.hasher.finalize(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: TransferId = TransferId([7; 16]);

    fn entry(parent: Option<u32>, name: &str, folder: bool) -> Entry {
        Entry {
            parent,
            name: name.into(),
            folder,
            size: if folder { 0 } else { 5 },
            modified: Modified(-3, 250),
            executable: false,
        }
    }

    fn sent(entries: Vec<Entry>) -> Result<Offer, Refused> {
        let mut manifest = Manifest::default();
        for entry in entries {
            manifest.push(entry);
        }
        let mut incoming = Incoming::default();
        // In pieces that end in the middle of everything.
        for piece in manifest.bytes(ID).chunks(7) {
            incoming.more(piece)?;
        }
        incoming.finish()
    }

    #[test]
    fn an_honest_offer_comes_out_as_it_went_in() {
        let entries = vec![
            entry(None, "Trip", true),
            entry(Some(0), "day 1", true),
            entry(Some(1), "ünï.jpg", false),
            entry(None, "note.txt", false),
        ];
        let offer = sent(entries.clone()).unwrap();
        assert_eq!(offer.transfer, ID);
        assert_eq!(offer.manifest.entries, entries);
        assert_eq!(offer.manifest.files, [2, 3]);
        assert_eq!(
            offer.manifest.path(Path::new("base"), 2),
            Path::new("base/Trip/day 1/ünï.jpg")
        );
        let contents = offer.manifest.contents();
        assert_eq!(contents.names, ["Trip", "note.txt"]);
        assert_eq!(
            (
                contents.items,
                contents.files,
                contents.folders,
                contents.bytes
            ),
            (2, 2, 1, 10)
        );
    }

    #[test]
    fn hostile_offers_are_refused_whole() {
        let ok = || entry(None, "ok", false);
        let deep = (0..=DEEPEST as u32 + 1)
            .map(|depth| entry(depth.checked_sub(1), "d", true))
            .collect();
        let mut heavy = vec![entry(None, "a", false), entry(None, "b", false)];
        heavy[0].size = i64::MAX as u64;
        heavy[1].size = u64::MAX - 5;
        let mut sized_folder = entry(None, "f", true);
        sized_folder.size = 1;
        for (what, entries) in [
            ("up", vec![ok(), entry(None, "..", true)]),
            ("absolute", vec![entry(None, "/etc", false)]),
            ("inside a file", vec![ok(), entry(Some(0), "x", false)]),
            ("inside itself", vec![entry(Some(0), "x", true)]),
            (
                "inside a later one",
                vec![entry(Some(1), "x", false), entry(None, "d", true)],
            ),
            ("twice", vec![ok(), ok()]),
            ("too deep", deep),
            ("too heavy", heavy),
            ("a folder with a size", vec![sized_folder]),
            ("nothing", vec![]),
        ] {
            assert!(sent(entries).is_err(), "{what}");
        }
        let mut endless = Incoming::default();
        let refused = (0..2000).find_map(|_| endless.more(&[0x41; 65000]).err());
        assert!(refused.is_some());
        let mut cut = Incoming::default();
        cut.more(&Manifest::default().bytes(ID)).unwrap();
        cut.more(&[0; HEAD - 1]).unwrap();
        assert!(cut.finish().is_err());
    }

    #[test]
    fn names_that_clash_here_are_numbered_and_none_is_lost() {
        let offer = sent(vec![
            entry(None, "A.txt", false),
            entry(None, "a 2.txt", false),
            entry(None, "a.txt", false),
            entry(None, "a\u{200b}.txt", false),
            entry(None, "D", true),
            entry(None, "d", true),
            entry(Some(5), "A.txt", false),
        ])
        .unwrap();
        let names: Vec<_> = offer
            .manifest
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "A.txt", "a 2.txt", "a 3.txt", "a 4.txt", "D", "d 2", "A.txt"
            ]
        );
    }

    /// Went quadratic, and took minutes, when numbering started again at 2 for each name, and once
    /// more when it did so for each of many long names that are cut to the same one.
    #[test]
    fn many_clashing_names_take_no_time() {
        let short = (0..20_000).map(|index| {
            let hidden = (0..15).map(|bit| match index >> bit & 1 {
                1 => '\u{200e}',
                _ => '\u{200f}',
            });
            format!("a{}.txt", hidden.collect::<String>())
        });
        let long = (0..10_000).flat_map(|index| {
            let name = format!("{}{index:06x}", "n".repeat(249));
            [format!("{name}\u{200b}"), name]
        });
        for names in [short.collect::<Vec<_>>(), long.collect()] {
            let entries = names.iter().map(|name| entry(None, name, false)).collect();
            let started = std::time::Instant::now();
            assert_eq!(sent(entries).unwrap().manifest.entries.len(), 20_000);
            assert!(started.elapsed() < Duration::from_secs(10));
        }
    }

    #[test]
    fn times_before_1970_and_beyond_reason_are_survived() {
        let time = UNIX_EPOCH - Duration::from_millis(1500);
        assert_eq!(Modified(-2, 500_000_000).time(), Some(time));
        let _ = Modified(i64::MIN, 999_999_999).time();
        let _ = Modified(i64::MAX, 999_999_999).time();
    }

    #[test]
    fn a_file_is_measured_as_it_is_now() {
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        fs::create_dir(at("sent")).unwrap();
        fs::write(at("film"), "").unwrap();
        fs::hard_link(at("film"), at("sent/film")).unwrap();
        // Seen red: Windows doesn't tell the other folder of this until somebody opens the file.
        fs::write(at("film"), "twelve bytes").unwrap();
        let load = Load::measure(&[at("sent")], || false).unwrap();
        assert_eq!(load.manifest.total, 12);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_left_out_and_things_of_one_name_are_both_sent() {
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        fs::create_dir_all(at("one/empty")).unwrap();
        fs::create_dir_all(at("two")).unwrap();
        fs::write(at("one/a.txt"), "1").unwrap();
        fs::write(at("two/a.txt"), "22").unwrap();
        std::os::unix::fs::symlink(at("two/a.txt"), at("one/link")).unwrap();
        std::os::unix::fs::symlink(at("two"), at("folder link")).unwrap();
        let load = Load::measure(
            &[
                at("one"),
                at("one/a.txt"),
                at("two/a.txt"),
                at("one/a.txt"),
                at("folder link"),
            ],
            || false,
        )
        .unwrap();
        let manifest = &load.manifest;
        let names: Vec<_> = manifest
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["one", "a.txt", "a 2.txt", "a.txt", "empty"]);
        for (index, entry) in manifest.entries.iter().enumerate() {
            assert!(load.path(index as u32).exists(), "{entry:?}");
        }
        assert_eq!(load.path(2), at("two/a.txt"));
        assert_eq!(load.path(3), at("one/a.txt"));
        assert_eq!(
            Load::measure(&[at("folder link")], || false).unwrap_err(),
            Failure::Nothing
        );
    }
}

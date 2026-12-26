//! What is kept from one start to the next: the key, the few settings, and the devices we know.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::{PeerId, TransferId};
use crate::channel::Key;

/// How many addresses that the user gave are tried again at the next start.
const VISITS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub always_accept: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `None` until the user chooses, and then the computer's own name counts.
    pub name: Option<String>,
    pub folder: Option<PathBuf>,
    /// Addresses at which the user found somebody, the latest last.
    pub visits: Vec<String>,
    /// By the id in hex.
    known: BTreeMap<String, Known>,
}

pub struct Home {
    dir: PathBuf,
    pub settings: Settings,
    /// Held while the engine runs, so that two never write the same settings.
    lock: Option<File>,
}

impl Home {
    pub fn open(dir: &Path) -> io::Result<(Self, Key)> {
        fs::create_dir_all(dir)?;
        only_for_us(dir, 0o700)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "Pond is running already",
                ));
            }
            // Some file systems have no locks. Two engines are unlikely, and no start is worse.
            Err(TryLockError::Error(_)) => {}
        }
        let key = Self::key(&dir.join("key"))?;
        let path = dir.join("settings.json");
        let settings = match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|_| {
                // Kept for whoever wants to know what was in it. Starting is more important.
                let _ = fs::rename(&path, dir.join("settings.damaged.json"));
                Settings::default()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Settings::default(),
            Err(error) => return Err(error),
        };
        let home = Self {
            dir: dir.into(),
            settings,
            lock: Some(lock),
        };
        home.sweep();
        Ok((home, key))
    }

    fn key(path: &Path) -> io::Result<Key> {
        match File::open(path) {
            Ok(mut file) => {
                let mut private = Vec::new();
                file.read_to_end(&mut private)?;
                if let Ok(private) = private.try_into() {
                    only_for_us(path, 0o600)?;
                    return Ok(Key::new(private));
                }
                fs::rename(path, path.with_extension("damaged"))?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let private = Key::generate()?;
        write_whole(path, &private)?;
        Ok(Key::new(private))
    }

    /// Lets another engine have it. Nothing is written after this.
    pub fn close(&mut self) {
        if let Some(lock) = self.lock.take() {
            let _ = lock.unlock();
        }
    }

    pub fn known(&self, id: PeerId) -> Option<Known> {
        self.settings.known.get(&hex(&id.0)).copied()
    }

    /// Remembers a device. What was known stays so: accepting once doesn't take back "always".
    pub fn remember(&mut self, id: PeerId, always_accept: bool) {
        let before = self.known(id);
        let now = Known {
            always_accept: always_accept || before.is_some_and(|known| known.always_accept),
        };
        if before != Some(now) {
            self.settings.known.insert(hex(&id.0), now);
            self.save();
        }
    }

    /// Forgets a device, unless everything from it is accepted.
    pub fn forget(&mut self, id: PeerId) {
        if self.known(id).is_some_and(|known| !known.always_accept) {
            self.settings.known.remove(&hex(&id.0));
            self.save();
        }
    }

    pub fn ask_again(&mut self, id: PeerId) {
        if let Some(known) = self.settings.known.get_mut(&hex(&id.0)) {
            known.always_accept = false;
            self.save();
        }
    }

    pub fn visited(&mut self, address: &str) {
        let visits = &mut self.settings.visits;
        if visits.last().is_some_and(|last| last == address) {
            return;
        }
        visits.retain(|visit| visit != address);
        visits.push(address.into());
        if visits.len() > VISITS {
            visits.remove(0);
        }
        self.save();
    }

    /// The settings stay in force for this run even if they can't be written.
    pub fn save(&self) {
        if self.lock.is_none() {
            return;
        }
        if let Ok(text) = serde_json::to_vec_pretty(&self.settings) {
            let _ = write_whole(&self.dir.join("settings.json"), &text);
        }
    }

    /// Notes where a transfer puts its unfinished files, in case we never get to clear them away.
    pub fn note_unfinished(&self, id: TransferId, staging: &Path) {
        let dir = self.dir.join("unfinished");
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join(hex(&id.0)), staging.as_os_str().as_encoded_bytes());
    }

    pub fn finished(&self, id: TransferId) {
        let _ = fs::remove_file(self.dir.join("unfinished").join(hex(&id.0)));
    }

    /// Clears away what was unfinished when we were last stopped without warning.
    fn sweep(&self) {
        let Ok(notes) = fs::read_dir(self.dir.join("unfinished")) else {
            return;
        };
        for note in notes.flatten() {
            let name = note.file_name().to_string_lossy().into_owned();
            let staging = fs::read(note.path())
                .ok()
                .and_then(|path| String::from_utf8(path).ok())
                .map(PathBuf::from);
            // Only ever a folder that has the name we give to such folders.
            if let Some(staging) = staging
                && staging.file_name() == Some(staging_name(&name).as_ref())
            {
                let _ = fs::remove_dir_all(staging);
            }
            let _ = fs::remove_file(note.path());
        }
    }
}

/// The hidden folder that holds a transfer's files until all of them are there.
pub fn staging_name(transfer: &str) -> String {
    format!(".pond-{transfer}")
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Written beside its place first, so that a crash leaves the old contents or the new.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(new, path)
}

#[cfg(unix)]
fn only_for_us(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn only_for_us(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEM: PeerId = PeerId([3; 32]);

    #[test]
    fn everything_is_there_again_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (mut home, key) = Home::open(dir.path()).unwrap();
        assert!(Home::open(dir.path()).is_err(), "a second engine got in");
        home.settings.name = Some("Mira".into());
        home.remember(THEM, true);
        home.remember(THEM, false);
        home.visited("10.0.0.1");
        drop(home);
        let (mut home, again) = Home::open(dir.path()).unwrap();
        assert_eq!(again.id, key.id);
        assert_eq!(home.settings.name.as_deref(), Some("Mira"));
        assert_eq!(home.settings.visits, ["10.0.0.1"]);
        assert!(home.known(THEM).unwrap().always_accept);
        home.ask_again(THEM);
        drop(home);
        let (home, _) = Home::open(dir.path()).unwrap();
        assert!(!home.known(THEM).unwrap().always_accept);
    }

    #[cfg(unix)]
    #[test]
    fn the_key_is_for_its_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        drop(Home::open(dir.path()).unwrap());
        let mode = |name: &str| {
            let metadata = fs::metadata(dir.path().join(name)).unwrap();
            metadata.permissions().mode() & 0o777
        };
        assert_eq!((mode("key"), mode("")), (0o600, 0o700));
    }

    #[test]
    fn damaged_files_dont_stop_a_start_and_nobody_is_accepted_by_mistake() {
        let dir = tempfile::tempdir().unwrap();
        let (mut home, key) = Home::open(dir.path()).unwrap();
        home.remember(THEM, true);
        drop(home);
        fs::write(dir.path().join("settings.json"), "{\"known\": {").unwrap();
        fs::write(dir.path().join("key"), "short").unwrap();
        let (home, new) = Home::open(dir.path()).unwrap();
        assert_ne!(new.id, key.id);
        assert_eq!(home.known(THEM), None);
    }

    #[test]
    fn a_crash_leaves_nothing_behind_and_only_our_own_folders_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path().join("downloads");
        let id = TransferId([9; 16]);
        let staging = downloads.join(staging_name(&hex(&id.0)));
        fs::create_dir_all(staging.join("half")).unwrap();
        let (home, _) = Home::open(&dir.path().join("home")).unwrap();
        home.note_unfinished(id, &staging);
        home.note_unfinished(TransferId([1; 16]), &downloads);
        drop(home);
        Home::open(&dir.path().join("home")).unwrap();
        assert!(downloads.exists() && !staging.exists());
    }
}

//! Finds the other Ponds on the network and passes files between them.
//!
//! The window and the network meet in [`api`] only: the window sends [`Command`]s and gets
//! [`Event`]s. `docs/protocol.md` says what goes over the wire.
//!
//! Inside, a transfer is a thread or a few on each side, with plain blocking input and output:
//! there are never many, and each reads from top to bottom. `sending` and `receiving` hold the
//! two sides, `outflow` and `landing` the way of the bytes from and to the disk, `channel` the
//! encrypted connection, and `peers` who is there.

pub mod api;
mod batch;
mod channel;
mod device;
mod dial;
mod discovery;
mod engine;
mod home;
mod landing;
mod manifest;
mod many;
mod names;
#[cfg(windows)]
#[path = "windows.rs"]
mod on_windows;
mod outflow;
mod pace;
mod peers;
mod receiving;
mod sending;
mod story;
mod strangers;
mod wire;
mod words;

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub use api::*;

/// Where an engine keeps its things, and how it starts out.
#[derive(Clone, Debug)]
pub struct Config {
    /// Where the key and the settings are kept. Made if it isn't there. One engine at a time.
    pub home: PathBuf,
    /// Where received files go until the user chooses a folder.
    pub folder: PathBuf,
    /// What to be called until the user chooses a name. `None` is the computer's own name.
    pub name: Option<String>,
    /// `None` is 47800, or the next free one when that is taken. `Some(0)` is any free port.
    pub port: Option<u16>,
    /// Look for others, and be found. Without it, devices meet by [`Command::Visit`] only.
    pub discovery: bool,
}

/// How long to wait for others, and what else only tests change.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// For a handshake.
    pub handshake: Duration,
    /// For a sign of life on a connection.
    pub silence: Duration,
    /// For a connection that was lost during an accepted transfer.
    pub lost: Duration,
    /// For one that was lost, or never made, before that.
    pub unasked: Duration,
    /// Between two looks at whether a device is still there.
    pub look: Duration,
    /// The port that others are told, if they are to come by another way than the direct one.
    pub told_port: Option<u16>,
    /// Discovery on this computer only, where no firewall is in the way.
    pub loopback: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(5),
            silence: Duration::from_secs(8),
            lost: Duration::from_secs(120),
            unasked: Duration::from_secs(10),
            look: Duration::from_secs(4),
            told_port: None,
            loopback: false,
        }
    }
}

/// The real engine. It runs on its own threads until [`Command::Leave`], or until every sender of
/// commands is dropped.
pub struct Engine;

impl Engine {
    /// Fails if the home can't be used, which includes that another engine runs in it, or if there
    /// is no port to be had.
    pub fn start(config: Config) -> io::Result<Link> {
        engine::start(config, Tuning::default())
    }

    #[doc(hidden)]
    pub fn start_with(config: Config, tuning: Tuning) -> io::Result<Link> {
        engine::start(config, tuning)
    }
}

/// Locks, also after a thread died with the lock held: one broken transfer must not take the
/// others down.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

//! Reaching a device at one of the addresses that it may have.

use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::api::PeerId;
use crate::channel::{self, Channel, Gone, Key};

/// How much later each further address is tried. Most often the first one answers before that.
const APART: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unreached {
    Lost,
    /// Something answers there, but it speaks another version.
    Version,
    /// A Pond answers there, but not the wanted one.
    Wrong,
}

/// Calls all `addresses`, and gives the first connection to a device that is `wanted`.
pub fn reach(
    key: &Arc<Key>,
    addresses: &[SocketAddr],
    by: Instant,
    wanted: impl Fn(PeerId) -> bool,
) -> Result<(Channel, SocketAddr), Unreached> {
    let (answers, answered) = mpsc::channel();
    let is_done = Arc::new(AtomicBool::new(false));
    for (place, address) in addresses.iter().copied().enumerate() {
        let (key, answers, is_done) = (key.clone(), answers.clone(), is_done.clone());
        thread::spawn(move || {
            thread::sleep(APART * place as u32);
            if !is_done.load(Ordering::Relaxed) {
                let _ = answers.send((call(&key, address, by), address));
            }
        });
    }
    drop(answers);
    let mut worst = Unreached::Lost;
    while let Ok((result, address)) =
        answered.recv_timeout(by.saturating_duration_since(Instant::now()))
    {
        worst = worst.max(match result {
            Ok(channel) if wanted(channel.them) => {
                is_done.store(true, Ordering::Relaxed);
                return Ok((channel, address));
            }
            Ok(_) => Unreached::Wrong,
            Err(Gone::Version) => Unreached::Version,
            Err(_) => Unreached::Lost,
        });
    }
    Err(worst)
}

fn call(key: &Key, address: SocketAddr, by: Instant) -> channel::Result<Channel> {
    let left = by.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Gone::Lost);
    }
    channel::call(TcpStream::connect_timeout(&address, left)?, key, by)
}

//! A network that can be cut, stopped and slowed down.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub struct Proxy {
    pub port: u16,
    shared: Arc<Shared>,
}

struct Shared {
    /// The connections break after so many more bytes from the caller.
    left: AtomicU64,
    /// Bytes go nowhere, but the connections stay.
    silent: AtomicBool,
    /// New connections are refused.
    closed: AtomicBool,
    /// Bytes a second, towards the device behind.
    speed: AtomicU64,
    streams: Mutex<Vec<TcpStream>>,
}

impl Proxy {
    /// Passes connections on to `target` on this computer.
    pub fn start(target: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Shared {
            left: AtomicU64::new(u64::MAX),
            silent: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            speed: AtomicU64::new(u64::MAX),
            streams: Mutex::default(),
        });
        let weak = Arc::downgrade(&shared);
        thread::spawn(move || {
            for caller in listener.incoming().flatten() {
                let Some(shared) = weak.upgrade() else { return };
                if shared.closed.load(Ordering::Relaxed) {
                    continue;
                }
                let Ok(called) = TcpStream::connect(("127.0.0.1", target)) else {
                    continue;
                };
                for stream in [&caller, &called] {
                    let _ = stream.set_nodelay(true);
                    shared
                        .streams
                        .lock()
                        .unwrap()
                        .push(stream.try_clone().unwrap());
                }
                for (from, to, counts) in [
                    (
                        caller.try_clone().unwrap(),
                        called.try_clone().unwrap(),
                        true,
                    ),
                    (called, caller, false),
                ] {
                    let shared = shared.clone();
                    thread::spawn(move || pass(&shared, from, to, counts));
                }
            }
        });
        Self { port, shared }
    }

    /// Breaks all connections once `bytes` more have passed.
    pub fn cut_after(&self, bytes: u64) {
        self.shared.left.store(bytes, Ordering::SeqCst);
    }

    /// Breaks all connections now. New ones work.
    pub fn cut(&self) {
        for stream in self.shared.streams.lock().unwrap().drain(..) {
            hang_up(&stream);
        }
    }

    pub fn refuse(&self, refuse: bool) {
        self.shared.closed.store(refuse, Ordering::SeqCst);
        if refuse {
            self.cut();
        }
    }

    pub fn silence(&self, silent: bool) {
        self.shared.silent.store(silent, Ordering::SeqCst);
    }

    pub fn slow(&self, bytes_a_second: u64) {
        self.shared.speed.store(bytes_a_second, Ordering::SeqCst);
    }
}

fn pass(shared: &Shared, mut from: TcpStream, mut to: TcpStream, counts: bool) {
    let mut bytes = [0; 16 << 10];
    let mut due = Instant::now();
    while let Ok(read @ 1..) = from.read(&mut bytes) {
        while shared.silent.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
        let mut read = read;
        if counts {
            let speed = shared.speed.load(Ordering::Relaxed);
            due = due.max(Instant::now()) + Duration::from_secs_f64(read as f64 / speed as f64);
            thread::sleep(due.saturating_duration_since(Instant::now()));
            let before = shared
                .left
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    Some(if left == u64::MAX {
                        left
                    } else {
                        left.saturating_sub(read as u64)
                    })
                })
                .unwrap();
            if before <= read as u64 {
                read = before as usize;
                let _ = to.write_all(&bytes[..read]);
                // Once. The next connections are whole again.
                shared.left.store(u64::MAX, Ordering::SeqCst);
                break;
            }
        }
        if to.write_all(&bytes[..read]).is_err() {
            break;
        }
    }
    hang_up(&from);
    hang_up(&to);
}

/// In two steps: macOS refuses both at once when the other side has closed its own.
fn hang_up(stream: &TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.shutdown(Shutdown::Read);
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.cut();
    }
}

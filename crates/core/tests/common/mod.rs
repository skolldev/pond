//! Engines that meet over loopback, each with a home and a folder of its own.
#![allow(dead_code, reason = "each test file uses its own part of this")]

pub mod proxy;
pub mod stranger;

use std::collections::HashMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use async_channel::TryRecvError;
use pond_core::{
    Answer, Command, Config, Contents, Engine, Event, Link, Me, Outcome, Peer, PeerId, TransferId,
    Tuning,
};
use tempfile::TempDir;

/// Longer than anything here takes, also on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// Shorter waits than people get, so that tests about waiting are quick.
pub fn tuning() -> Tuning {
    Tuning {
        handshake: Duration::from_millis(1500),
        silence: Duration::from_secs(4),
        lost: Duration::from_secs(20),
        unasked: Duration::from_secs(4),
        look: Duration::from_secs(1),
        told_port: None,
        loopback: false,
    }
}

pub struct Device {
    pub link: Link,
    pub me: Me,
    pub port: u16,
    pub tuning: Tuning,
    pub dir: TempDir,
    seen: Vec<Event>,
}

impl Device {
    pub fn start(name: &str) -> Self {
        Self::tuned(name, tuning())
    }

    pub fn tuned(name: &str, tuning: Tuning) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("folder")).unwrap();
        Self::start_in(dir, name, free_port(), tuning)
    }

    pub fn start_in(dir: TempDir, name: &str, port: u16, tuning: Tuning) -> Self {
        Self::begin(dir, name, port, tuning, false)
    }

    /// One that looks for others by itself.
    pub fn discovering_in(dir: TempDir, name: &str, port: u16, tuning: Tuning) -> Self {
        Self::begin(dir, name, port, tuning, true)
    }

    fn begin(dir: TempDir, name: &str, port: u16, tuning: Tuning, discovery: bool) -> Self {
        let config = Config {
            home: dir.path().join("home"),
            folder: dir.path().join("folder"),
            name: Some(name.into()),
            port: Some(port),
            discovery,
        };
        let link = Engine::start_with(config, tuning).unwrap();
        let mut device = Self {
            link,
            me: Me {
                id: PeerId([0; 32]),
                name: String::new(),
                kind: Default::default(),
                folder: PathBuf::new(),
                addresses: Vec::new(),
            },
            port,
            tuning,
            dir,
            seen: Vec::new(),
        };
        let Event::Me(me) = device.next("the first event") else {
            panic!("the first event wasn't Me: {:?}", device.seen);
        };
        device.me = me;
        device
    }

    /// Leaves, and starts again with the same home and port.
    pub fn restart(self) -> Self {
        let (name, port, tuning) = (self.me.name.clone(), self.port, self.tuning);
        let dir = self.leave();
        Self::start_in(dir, &name, port, tuning)
    }

    /// Leaves, and waits until it has.
    pub fn leave(mut self) -> TempDir {
        self.command(Command::Leave);
        let end = Instant::now() + PATIENCE;
        while !matches!(self.link.events.try_recv(), Err(TryRecvError::Closed)) {
            assert!(Instant::now() < end, "it never left");
            std::thread::sleep(Duration::from_millis(1));
        }
        self.seen.clear();
        self.dir
    }

    pub fn command(&self, command: Command) {
        self.link.commands.try_send(command).unwrap();
    }

    fn next(&mut self, what: &str) -> Event {
        let end = Instant::now() + PATIENCE;
        loop {
            match self.link.events.try_recv() {
                Ok(event) => {
                    self.seen.push(event.clone());
                    return event;
                }
                Err(TryRecvError::Closed) => panic!("closed while waiting for {what}"),
                Err(TryRecvError::Empty) => {}
            }
            assert!(
                Instant::now() < end,
                "{} never saw {what}, but: {:#?}",
                self.me.name,
                self.seen
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The first event, from here on, that `pick` wants.
    pub fn wait<T>(&mut self, what: &str, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
        loop {
            if let Some(found) = pick(&self.next(what)) {
                return found;
            }
        }
    }

    /// Everything that happened so far, after what is still on its way.
    pub fn seen(&mut self) -> &[Event] {
        while let Ok(event) = self.link.events.try_recv() {
            self.seen.push(event);
        }
        &self.seen
    }

    pub fn wait_peer(&mut self, id: PeerId) -> Peer {
        self.wait("a peer", |event| match event {
            Event::Peer(peer) if peer.id == id => Some(peer.clone()),
            _ => None,
        })
    }

    pub fn wait_gone(&mut self, id: PeerId) {
        self.wait("a peer going", |event| {
            matches!(event, Event::Gone(gone) if *gone == id).then_some(())
        });
    }

    pub fn wait_offer(&mut self) -> Offered {
        self.wait("an offer", |event| match event {
            Event::Offered {
                transfer,
                from,
                contents,
                words,
                accepted,
            } => Some(Offered {
                transfer: *transfer,
                from: *from,
                contents: contents.clone(),
                words: words.clone(),
                accepted: *accepted,
            }),
            _ => None,
        })
    }

    pub fn wait_end(&mut self, id: TransferId) -> Outcome {
        self.wait("the end", |event| match event {
            Event::Ended { transfer, outcome } if *transfer == id => Some(outcome.clone()),
            _ => None,
        })
    }

    /// Waits for the first report that at least `bytes` have arrived.
    pub fn wait_arrived(&mut self, id: TransferId, bytes: u64) -> u64 {
        self.wait("progress", |event| match event {
            Event::Moving {
                transfer, arrived, ..
            } if *transfer == id && *arrived >= bytes => Some(*arrived),
            _ => None,
        })
    }

    pub fn wait_stalled(&mut self, id: TransferId, wanted: bool) {
        self.wait("a change of the connection", |event| match event {
            Event::Moving {
                transfer, stalled, ..
            } if *transfer == id && *stalled == wanted => Some(()),
            _ => None,
        });
    }

    pub fn answer(&self, transfer: TransferId, answer: Answer) {
        self.command(Command::Answer { transfer, answer });
    }

    pub fn cancel(&self, transfer: TransferId) {
        self.command(Command::Cancel { transfer });
    }

    pub fn send(&self, to: PeerId, paths: &[PathBuf]) -> TransferId {
        let transfer = new_id();
        self.command(Command::Send {
            transfer,
            to,
            paths: paths.to_vec(),
        });
        transfer
    }

    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// Where received files go.
    pub fn folder(&self) -> PathBuf {
        self.dir.path().join("folder")
    }

    /// A place for files to send.
    pub fn file(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.dir.path().join("mine").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    /// What was told about one transfer, checked against what `api.rs` promises.
    pub fn story(&mut self, id: TransferId) -> Vec<Event> {
        let events: Vec<_> = self
            .seen()
            .iter()
            .filter(|event| about(event) == Some(id))
            .cloned()
            .collect();
        check_order(&events);
        events
    }

    /// Nothing unfinished is left in the folder. What is cleared away after the end was told may
    /// take a moment.
    pub fn assert_tidy(&self) {
        let end = Instant::now() + PATIENCE;
        loop {
            let left: Vec<_> = fs::read_dir(self.folder())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .filter(|name| name.to_string_lossy().starts_with(".pond-"))
                .collect();
            if left.is_empty() {
                return;
            }
            assert!(Instant::now() < end, "left behind: {left:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[derive(Debug)]
pub struct Offered {
    pub transfer: TransferId,
    pub from: PeerId,
    pub contents: Contents,
    pub words: Option<String>,
    pub accepted: bool,
}

fn about(event: &Event) -> Option<TransferId> {
    match event {
        Event::Sending { transfer, .. }
        | Event::Offered { transfer, .. }
        | Event::Words { transfer, .. }
        | Event::Moving { transfer, .. }
        | Event::Ended { transfer, .. } => Some(*transfer),
        _ => None,
    }
}

/// The order at the top of `api.rs`, and that progress never goes back.
fn check_order(events: &[Event]) {
    let place = |event: &Event| match event {
        Event::Sending { .. } | Event::Offered { .. } => 0,
        Event::Words { .. } => 1,
        Event::Moving { .. } => 2,
        _ => 3,
    };
    let places: Vec<_> = events.iter().map(place).collect();
    assert!(places.is_sorted(), "out of order: {events:#?}");
    let count = |wanted| places.iter().filter(|place| **place == wanted).count();
    assert_eq!(count(0), 1, "not one start: {events:#?}");
    assert!(count(1) <= 1, "the words came twice: {events:#?}");
    assert_eq!(count(3), 1, "not one end: {events:#?}");
    let mut before = 0;
    for event in events {
        if let Event::Moving { arrived, total, .. } = event {
            assert!(before <= *arrived && arrived <= total, "{events:#?}");
            before = *arrived;
        }
    }
}

/// Two devices that see each other: `a` was told the address of `b`.
pub fn pair() -> (Device, Device) {
    let mut a = Device::start("Ann");
    let mut b = Device::start("Bob");
    meet(&mut a, &mut b);
    (a, b)
}

pub fn meet(a: &mut Device, b: &mut Device) {
    a.command(Command::Visit {
        address: b.address(),
    });
    assert_eq!(a.wait_peer(b.me.id).name, b.me.name);
    assert_eq!(b.wait_peer(a.me.id).name, a.me.name);
}

/// Two devices of which `a` reaches `b` only through a proxy.
pub fn pair_apart() -> (Device, Device, proxy::Proxy) {
    pair_between(tuning(), tuning())
}

/// The same, each with its own waits.
pub fn pair_between(ann: Tuning, bob: Tuning) -> (Device, Device, proxy::Proxy) {
    let port = free_port();
    let proxy = proxy::Proxy::start(port);
    let mut a = Device::tuned("Ann", ann);
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("folder")).unwrap();
    let tuning = Tuning {
        told_port: Some(proxy.port),
        ..bob
    };
    let mut b = Device::start_in(dir, "Bob", port, tuning);
    a.command(Command::Visit {
        address: format!("127.0.0.1:{}", proxy.port),
    });
    a.wait_peer(b.me.id);
    b.wait_peer(a.me.id);
    (a, b, proxy)
}

/// Has `b` accept everything from `a` from now on.
pub fn befriend(a: &mut Device, b: &mut Device) {
    let path = a.file("first", "contact");
    let id = a.send(b.me.id, &[path]);
    let offer = b.wait_offer();
    b.answer(offer.transfer, Answer::AcceptAlways);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
    assert!(matches!(b.wait_end(id), Outcome::Arrived { .. }));
}

pub fn new_id() -> TransferId {
    let mut id = [0; 16];
    getrandom::fill(&mut id).unwrap();
    TransferId(id)
}

/// A port that nobody has. Another test could get it in between, so each asks for others.
pub fn free_port() -> u16 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Below the range that the system hands out to callers, and different in each test program.
    let start = 20_000 + u64::from(std::process::id()) % 280 * 100;
    loop {
        let port = start + NEXT.fetch_add(1, Ordering::Relaxed) % 100;
        if TcpListener::bind(("0.0.0.0", port as u16)).is_ok() {
            return port as u16;
        }
    }
}

/// Bytes that look random, and are the same each time.
pub fn noise(length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    blake3::Hasher::new().finalize_xof().fill(&mut bytes);
    bytes
}

/// Everything below a folder: contents by path, and `None` for folders.
pub fn tree(folder: &Path) -> HashMap<PathBuf, Option<blake3::Hash>> {
    let mut found = HashMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(folder).unwrap().to_path_buf();
            if path.is_dir() {
                found.insert(name, None);
                folders.push(path);
            } else {
                found.insert(name, Some(blake3::hash(&fs::read(path).unwrap())));
            }
        }
    }
    found
}

pub fn modified(path: &Path) -> SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

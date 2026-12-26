//! A scripted engine, for working on the window: `POND_DEMO=three` and so on, see [`Scene`].
//!
//! It answers [`Command`]s with [`Event`]s as the real one does, about people and files that don't
//! exist, and it touches neither the network nor the disk.

use std::path::{Path, PathBuf};
use std::time::Duration;

use pond_core::api::{
    Answer, Command, Contents, DeviceKind, Event, Failure, Link, Me, Outcome, Peer, PeerId,
    TransferId, Trouble,
};

use crate::clock::{self, Moment};

/// How things stand when the window opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Alone,
    One,
    Three,
    Seven,
    Twelve,
    /// Somebody new offers a file, and both see two words.
    FirstOffer,
    /// Somebody known offers photos.
    Offer,
    /// We offer a file to somebody new.
    FirstMeeting,
    Sending,
    Receiving,
    /// Three at once, in both directions.
    Busy,
    Stalled,
    Declined,
    /// Not enough room over there.
    Failed,
    /// Three things have come.
    Received,
    /// Ten have come, one after another: more than the shore holds.
    Full,
    /// Ten things at once for one of them, and nobody has said yes.
    Queue,
    /// Ten offers at once from one of them.
    Offers,
    LongNames,
    /// A folder of thousands of files.
    Folder,
    Offline,
    CantLook,
    /// Behind a firewall.
    Walled,
}

impl Scene {
    pub const ALL: [(&str, Self); 23] = [
        ("alone", Self::Alone),
        ("one", Self::One),
        ("three", Self::Three),
        ("seven", Self::Seven),
        ("twelve", Self::Twelve),
        ("first-offer", Self::FirstOffer),
        ("offer", Self::Offer),
        ("first-meeting", Self::FirstMeeting),
        ("sending", Self::Sending),
        ("receiving", Self::Receiving),
        ("busy", Self::Busy),
        ("stalled", Self::Stalled),
        ("declined", Self::Declined),
        ("failed", Self::Failed),
        ("received", Self::Received),
        ("full", Self::Full),
        ("queue", Self::Queue),
        ("offers", Self::Offers),
        ("long-names", Self::LongNames),
        ("folder", Self::Folder),
        ("offline", Self::Offline),
        ("cant-look", Self::CantLook),
        ("walled", Self::Walled),
    ];

    /// The one that `POND_DEMO` names, if it is set.
    pub fn from_env() -> Option<Self> {
        let wanted = std::env::var("POND_DEMO").ok()?;
        let found = Self::ALL.iter().find(|(name, _)| *name == wanted);
        if found.is_none() {
            let names: Vec<_> = Self::ALL.iter().map(|(name, _)| *name).collect();
            eprintln!("POND_DEMO is one of: {}", names.join(", "));
        }
        Some(found.map_or(Self::Three, |(_, scene)| *scene))
    }
}

/// Runs the script beside the window, in real time.
pub fn start(scene: Scene) -> Link {
    let (demo, link) = Demo::new(scene);
    std::thread::spawn(move || {
        let mut demo = demo;
        loop {
            demo.advance(clock_now());
            if demo.left {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    link
}

/// Another thread has its own idea of when Pond started, and that is fine for a script.
fn clock_now() -> Moment {
    clock::now()
}

const NAMES: [(&str, DeviceKind); 12] = [
    ("Mira’s MacBook Air", DeviceKind::Laptop),
    ("Studio iMac", DeviceKind::Desktop),
    ("Jonas’s ThinkPad", DeviceKind::Laptop),
    ("Priya’s MacBook Pro", DeviceKind::Laptop),
    ("Kitchen Mac mini", DeviceKind::Desktop),
    ("Tomás’s Surface", DeviceKind::Laptop),
    ("Reading Room", DeviceKind::Desktop),
    ("Anouk’s MacBook", DeviceKind::Laptop),
    ("Render Box", DeviceKind::Desktop),
    ("Lena’s Framework", DeviceKind::Laptop),
    ("Workshop PC", DeviceKind::Desktop),
    ("Old Faithful", DeviceKind::Desktop),
];

const LONG_NAMES: [(&str, DeviceKind); 5] = [
    (
        "Alexandra Konstantinopoulou-Hawthorne’s MacBook Pro 16-inch",
        DeviceKind::Laptop,
    ),
    (
        "conference-room-3-presentation-machine",
        DeviceKind::Desktop,
    ),
    ("研究室のデスクトップ・コンピューター", DeviceKind::Desktop),
    ("Mira’s MacBook Air", DeviceKind::Laptop),
    ("x", DeviceKind::Laptop),
];

/// What becomes of a sending.
#[derive(Clone, Debug)]
enum End {
    Arrives,
    Declines,
    /// The connection is lost at this part, and never comes back.
    Stalls(f64),
    Fails(f64, Failure),
}

struct Flow {
    id: TransferId,
    with: usize,
    sending: bool,
    contents: Contents,
    end: End,
    arrived: f64,
    speed: f64,
    /// When the next word about it comes. `None` while it waits for an answer from the user.
    next: Option<Moment>,
    moving: bool,
    stalled: bool,
}

enum Job {
    Say(Event),
    Begin(Flow),
    Agree(TransferId),
}

pub struct Demo {
    scene: Scene,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    now: Moment,
    me: Me,
    peers: Vec<Peer>,
    jobs: Vec<(Moment, Job)>,
    flows: Vec<Flow>,
    pub left: bool,
}

const TICK: Duration = Duration::from_millis(100);

impl Demo {
    pub fn new(scene: Scene) -> (Self, Link) {
        let (command, commands) = async_channel::unbounded();
        let (event, events) = async_channel::unbounded();
        let me = Me {
            id: id_of("Sam’s MacBook Pro"),
            name: "Sam’s MacBook Pro".into(),
            kind: DeviceKind::Laptop,
            folder: PathBuf::from("/Users/sam/Downloads"),
            addresses: vec![([192, 168, 1, 24], 47800).into()],
        };
        let mut demo = Self {
            scene,
            commands,
            events: event,
            now: clock::now(),
            me,
            peers: Vec::new(),
            jobs: Vec::new(),
            flows: Vec::new(),
            left: false,
        };
        demo.set_the_scene();
        let link = Link {
            commands: command,
            events,
        };
        (demo, link)
    }

    fn set_the_scene(&mut self) {
        let count = match self.scene {
            Scene::Alone | Scene::Offline | Scene::CantLook | Scene::Walled => 0,
            Scene::One => 1,
            Scene::Seven | Scene::Busy => 7,
            Scene::Twelve => 12,
            Scene::LongNames => LONG_NAMES.len(),
            _ => 3,
        };
        let names = if self.scene == Scene::LongNames {
            &LONG_NAMES[..]
        } else {
            &NAMES[..]
        };
        self.say(0, Event::Me(self.me.clone()));
        for (at, (name, kind)) in names.iter().take(count).enumerate() {
            let known = at != 2;
            self.peers.push(Peer {
                id: id_of(name),
                name: (*name).into(),
                kind: *kind,
                known,
                always_accept: at == 4,
            });
            self.say(60 + 70 * at as u64, Event::Peer(self.peers[at].clone()));
        }
        const SOON: u64 = 1200;
        match self.scene {
            Scene::Offline => self.say(100, Event::Trouble(Trouble::Offline)),
            Scene::CantLook => self.say(100, Event::Trouble(Trouble::CantLook)),
            Scene::Walled => self.say(100, Event::Trouble(Trouble::Walled)),
            Scene::FirstOffer => {
                let contents = contents(&["Contract, signed.pdf"], 0, 1, 2_400_000);
                self.offer(SOON, 2, contents);
            }
            Scene::Offer => {
                let names = [
                    "IMG_2031.heic",
                    "IMG_2032.heic",
                    "IMG_2035.heic",
                    "IMG_2036.heic",
                    "IMG_2040.heic",
                    "IMG_2041.heic",
                    "IMG_2044.heic",
                    "IMG_2047.heic",
                ];
                self.offer(SOON, 0, contents(&names, 0, 8, 48_000_000));
            }
            Scene::FirstMeeting => self.sends(SOON, 2, &["Contract, signed.pdf"], End::Arrives),
            Scene::Sending => self.sends(SOON, 0, &["harbour.mov"], End::Arrives),
            Scene::Folder => self.sends(SOON, 0, &["Iceland"], End::Arrives),
            Scene::Stalled => self.sends(SOON, 0, &["harbour.mov"], End::Stalls(0.45)),
            Scene::Declined => self.sends(SOON, 0, &["harbour.mov"], End::Declines),
            Scene::Failed => {
                let failure = Failure::NoRoom {
                    needed: 4_200_000_000,
                    free: 900_000_000,
                };
                self.sends(SOON, 0, &["harbour.mov"], End::Fails(0.4, failure));
            }
            Scene::Receiving => {
                let contents = contents(&["Lake at dawn.jpg"], 0, 1, 112_000_000);
                self.receives(SOON, 0, contents);
            }
            Scene::Received => {
                self.receives(300, 1, contents(&["Floor plan.pdf"], 0, 1, 900_000));
                self.receives(1000, 0, contents(&["Iceland"], 1, 214, 21_000_000));
                self.receives(1700, 0, contents(&["Lake at dawn.jpg"], 0, 1, 6_100_000));
            }
            Scene::Full => {
                for at in 0..10 {
                    let name = format!("Sketch {}.pdf", at + 1);
                    let contents = contents(&[&name], 0, 1, 900_000);
                    self.receives(300 + 1500 * at, at as usize % 3, contents);
                }
            }
            Scene::Queue => {
                for at in 0..10 {
                    let name = format!("Sketch {}.pdf", at + 1);
                    self.sends(SOON + 20 * at, 0, &[&name], End::Arrives);
                }
            }
            Scene::Offers => {
                for at in 0..10 {
                    let name = format!("Sketch {}.pdf", at + 1);
                    self.offer(SOON + 20 * at, 0, contents(&[&name], 0, 1, 900_000));
                }
            }
            Scene::Busy => {
                self.sends(600, 0, &["harbour.mov"], End::Arrives);
                self.sends(
                    900,
                    0,
                    &["Notes.md", "Budget.xlsx", "Map.pdf"],
                    End::Arrives,
                );
                self.receives(1100, 0, contents(&["Lake at dawn.jpg"], 0, 1, 88_000_000));
                self.sends(1300, 3, &["Iceland"], End::Arrives);
                self.receives(1500, 5, contents(&["demo.zip"], 0, 1, 310_000_000));
            }
            _ => {}
        }
    }

    fn at(&self, ms: u64) -> Moment {
        self.now + Duration::from_millis(ms)
    }

    fn say(&mut self, ms: u64, event: Event) {
        self.jobs.push((self.at(ms), Job::Say(event)));
    }

    fn flow(&self, with: usize, sending: bool, contents: Contents, end: End) -> Flow {
        let mut id = [0; 16];
        id[0] = self.jobs.len() as u8 + 1;
        id[1] = with as u8;
        id[9] = 0x5a;
        // A small file takes a moment, and a big one goes as fast as a good network.
        let speed = (contents.bytes as f64 / 7.).clamp(4e6, 108e6);
        Flow {
            id: TransferId(id),
            with,
            sending,
            contents,
            end,
            arrived: 0.,
            speed,
            next: None,
            moving: false,
            stalled: false,
        }
    }

    fn sends(&mut self, ms: u64, to: usize, names: &[&str], end: End) {
        let paths: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
        let flow = self.flow(to, true, measure(&paths), end);
        self.jobs.push((self.at(ms), Job::Begin(flow)));
    }

    /// Somebody asks, and waits for the user.
    fn offer(&mut self, ms: u64, from: usize, contents: Contents) {
        let flow = self.flow(from, false, contents, End::Arrives);
        self.jobs.push((self.at(ms), Job::Begin(flow)));
    }

    /// Something comes from somebody whose files are always accepted.
    fn receives(&mut self, ms: u64, from: usize, contents: Contents) {
        let mut flow = self.flow(from, false, contents, End::Arrives);
        flow.moving = true;
        self.jobs.push((self.at(ms), Job::Begin(flow)));
    }

    /// Goes on to `now`: takes in what the window wants, and says what happened since.
    pub fn advance(&mut self, now: Moment) {
        self.now = now;
        while let Ok(command) = self.commands.try_recv() {
            self.obey(command);
        }
        while let Some(at) = self.jobs.iter().position(|(at, _)| *at <= now) {
            match self.jobs.remove(at).1 {
                Job::Say(event) => self.emit(event),
                Job::Begin(flow) => self.begin(flow),
                Job::Agree(id) => self.agree(id),
            }
        }
        let mut flows = std::mem::take(&mut self.flows);
        flows.retain_mut(|flow| !self.go_on(flow));
        self.flows.append(&mut flows);
    }

    fn emit(&self, event: Event) {
        let _ = self.events.try_send(event);
    }

    fn begin(&mut self, mut flow: Flow) {
        let peer = &self.peers[flow.with];
        let (id, with) = (flow.id, peer.id);
        let words = (!peer.known).then(|| "quiet heron".to_owned());
        if flow.sending {
            self.emit(Event::Sending {
                transfer: id,
                to: with,
                contents: flow.contents.clone(),
            });
            if let Some(words) = words {
                self.emit(Event::Words {
                    transfer: id,
                    words,
                });
            }
            let thinks = if peer.known { 900 } else { 5200 };
            self.jobs.push((self.at(thinks), Job::Agree(id)));
        } else {
            self.emit(Event::Offered {
                transfer: id,
                from: with,
                contents: flow.contents.clone(),
                words: words.filter(|_| !flow.moving),
                accepted: flow.moving,
            });
            if flow.moving {
                flow.next = Some(self.now + TICK);
            }
        }
        self.flows.push(flow);
    }

    /// The other side says what it does with ours.
    fn agree(&mut self, id: TransferId) {
        let Some(at) = self.flows.iter().position(|flow| flow.id == id) else {
            return;
        };
        if matches!(self.flows[at].end, End::Declines) {
            self.flows.remove(at);
            self.emit(Event::Ended {
                transfer: id,
                outcome: Outcome::Declined,
            });
            return;
        }
        let with = self.flows[at].with;
        self.flows[at].next = Some(self.now + TICK);
        self.meet(with, false);
    }

    fn meet(&mut self, with: usize, always: bool) {
        let peer = &mut self.peers[with];
        if !peer.known || (always && !peer.always_accept) {
            peer.known = true;
            peer.always_accept |= always;
            let event = Event::Peer(peer.clone());
            self.emit(event);
        }
    }

    /// One more word about a transfer, and whether it was the last.
    fn go_on(&mut self, flow: &mut Flow) -> bool {
        while let Some(next) = flow.next.filter(|next| *next <= self.now) {
            flow.next = Some(next + TICK);
            let total = flow.contents.bytes as f64;
            let limit = match flow.end {
                End::Stalls(part) | End::Fails(part, _) => total * part,
                _ => total,
            };
            flow.arrived = (flow.arrived + flow.speed * TICK.as_secs_f64()).min(limit);
            let there = flow.arrived >= limit;
            if there && let End::Fails(_, failure) = &flow.end {
                self.emit(Event::Ended {
                    transfer: flow.id,
                    outcome: Outcome::Failed(failure.clone()),
                });
                return true;
            }
            let stalled = there && matches!(flow.end, End::Stalls(_));
            if stalled && flow.stalled {
                return false;
            }
            flow.stalled = stalled;
            let left = (total - flow.arrived) / flow.speed;
            self.emit(Event::Moving {
                transfer: flow.id,
                arrived: flow.arrived as u64,
                total: flow.contents.bytes,
                speed: flow.speed as u64,
                left: (!stalled).then(|| Duration::from_secs_f64(left)),
                stalled,
            });
            if there && !stalled {
                let folder = &self.me.folder;
                let paths = flow.contents.names.iter().map(|name| folder.join(name));
                let paths = if flow.sending {
                    Vec::new()
                } else {
                    paths.collect()
                };
                self.emit(Event::Ended {
                    transfer: flow.id,
                    outcome: Outcome::Arrived { paths },
                });
                return true;
            }
        }
        false
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Send {
                transfer,
                to,
                paths,
            } => {
                let Some(with) = self.peers.iter().position(|peer| peer.id == to) else {
                    self.emit(Event::Ended {
                        transfer,
                        outcome: Outcome::Failed(Failure::Lost),
                    });
                    return;
                };
                let mut flow = self.flow(with, true, measure(&paths), End::Arrives);
                flow.id = transfer;
                self.jobs.push((self.at(80), Job::Begin(flow)));
            }
            Command::Answer { transfer, answer } => {
                let Some(at) = self.flows.iter().position(|flow| flow.id == transfer) else {
                    return;
                };
                if answer == Answer::Decline {
                    self.flows.remove(at);
                    self.emit(Event::Ended {
                        transfer,
                        outcome: Outcome::Declined,
                    });
                    return;
                }
                let with = self.flows[at].with;
                self.flows[at].next = Some(self.now + TICK);
                self.meet(with, answer == Answer::AcceptAlways);
            }
            Command::Cancel { transfer } => {
                self.flows.retain(|flow| flow.id != transfer);
                self.jobs
                    .retain(|(_, job)| !matches!(job, Job::Begin(flow) if flow.id == transfer));
                self.emit(Event::Ended {
                    transfer,
                    outcome: Outcome::Cancelled { by_us: true },
                });
            }
            Command::Visit { address } => {
                if address.starts_with("192.168.") && self.peers.len() < NAMES.len() {
                    let (name, kind) = NAMES[self.peers.len()];
                    let peer = Peer {
                        id: id_of(name),
                        name: name.into(),
                        kind,
                        known: false,
                        always_accept: false,
                    };
                    self.peers.push(peer.clone());
                    self.say(700, Event::Peer(peer));
                } else {
                    self.say(1100, Event::NotFound { address });
                }
            }
            Command::Rename { name } => {
                self.me.name = name;
                self.emit(Event::Me(self.me.clone()));
            }
            Command::SaveTo { folder } => {
                self.me.folder = folder;
                self.emit(Event::Me(self.me.clone()));
            }
            Command::StopAlwaysAccepting { peer } => {
                if let Some(peer) = self.peers.iter_mut().find(|known| known.id == peer) {
                    peer.always_accept = false;
                    let event = Event::Peer(peer.clone());
                    self.emit(event);
                }
            }
            Command::Leave => {
                self.left = true;
                self.events.close();
            }
        }
    }
}

/// The same made-up device tomorrow, too.
fn id_of(name: &str) -> PeerId {
    let mut state = 0xcbf2_9ce4_8422_2325u64;
    for byte in name.bytes() {
        state = (state ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    PeerId(std::array::from_fn(|_| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 24) as u8
    }))
}

fn contents(names: &[&str], folders: usize, files: usize, bytes: u64) -> Contents {
    Contents {
        names: names.iter().map(|name| (*name).into()).collect(),
        items: names.len(),
        files,
        folders,
        bytes,
    }
}

/// Makes up what is in files that needn't exist, from their names alone.
fn measure(paths: &[PathBuf]) -> Contents {
    let mut found = Contents {
        items: paths.len(),
        ..Default::default()
    };
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let seed = u64::from(id_of(&name).0[0]);
        let is_folder = Path::new(name.as_ref()).extension().is_none();
        let (files, bytes) = if is_folder {
            (4217, 3_100_000_000)
        } else if name.ends_with(".mov") {
            (1, 112_000_000)
        } else {
            (1, 2_000_000 + seed * 90_000)
        };
        found.folders += usize::from(is_folder);
        found.files += files;
        found.bytes += bytes;
        if found.names.len() < 8 {
            found.names.push(name.into_owned());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(demo: &mut Demo, link: &Link, seconds: u64) -> Vec<Event> {
        let mut heard = Vec::new();
        for _ in 0..seconds * 60 {
            demo.advance(demo.now + Duration::from_micros(16_667));
            while let Ok(event) = link.events.try_recv() {
                heard.push(event);
            }
        }
        heard
    }

    #[test]
    fn a_sending_goes_through_the_events_in_the_order_the_contract_gives() {
        let (mut demo, link) = Demo::new(Scene::Three);
        run(&mut demo, &link, 1);
        let transfer = TransferId([7; 16]);
        let to = demo.peers[2].id;
        let paths = vec!["/nowhere/harbour.mov".into()];
        link.commands
            .try_send(Command::Send {
                transfer,
                to,
                paths,
            })
            .unwrap();
        let heard = run(&mut demo, &link, 16);
        let of = |wanted: fn(&Event) -> bool| heard.iter().position(wanted).unwrap();
        let sending = of(|e| matches!(e, Event::Sending { .. }));
        let words = of(|e| matches!(e, Event::Words { .. }));
        let moving = of(|e| matches!(e, Event::Moving { .. }));
        let ended = of(|e| matches!(e, Event::Ended { .. }));
        assert!(sending < words && words < moving && moving < ended);
        assert_eq!(ended, heard.len() - 1);
    }

    #[test]
    fn every_scene_runs_and_can_be_left() {
        for (_, scene) in Scene::ALL {
            let (mut demo, link) = Demo::new(scene);
            assert!(matches!(run(&mut demo, &link, 4)[0], Event::Me(_)));
            link.commands.try_send(Command::Leave).unwrap();
            run(&mut demo, &link, 1);
            assert!(demo.left && link.events.is_closed());
        }
    }
}

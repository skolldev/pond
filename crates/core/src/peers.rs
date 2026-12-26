//! Who is there.
//!
//! An announcement or an address says only where to look. A device is shown once it has answered
//! there and proved its key, and for as long as it goes on answering: each is greeted every few
//! seconds, unless it greets us first. So one that crashed or fell asleep is noticed soon, and a
//! lost multicast packet makes nobody disappear. Only a Pond of another version can't prove
//! anything to us. It is shown while one answers there, as nobody that we know.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::api::{DeviceKind, Event, Peer, PeerId};
use crate::channel::{Channel, Gone};
use crate::dial::{Unreached, reach};
use crate::engine::{PORT, Pond, State};
use crate::lock;
use crate::wire::{Hello, kind};

/// The most devices that are looked after. More than that aren't in one room.
const MOST: usize = 64;
/// How many addresses of one device are tried.
const ADDRESSES: usize = 8;
/// So many greetings in a row stay unanswered before a device counts as gone.
const MISSES: u32 = 3;
const GREETING: Duration = Duration::from_millis(2500);
/// After a missed greeting, the next comes sooner.
const SOON: Duration = Duration::from_millis(800);
/// How long a goodbye to everybody may hold up closing.
const GOODBYE: Duration = Duration::from_millis(300);
/// How long to look for a device at an address that the user gave.
const VISIT: Duration = Duration::from_secs(4);
/// How often such an address is tried again while nobody is there.
const REVISIT: Duration = Duration::from_secs(20);
/// Ports after the first that a Pond may have, when the first was taken.
pub const PORTS: u16 = 5;

/// A device that we have heard of.
struct Seen {
    name: String,
    kind: DeviceKind,
    /// The window has it.
    shown: bool,
    /// The one that worked last is first.
    addresses: Vec<SocketAddr>,
    /// Discovery says that it is there.
    announced: bool,
    /// What its announcement says that it is, if that is a Pond of another version. Anybody can
    /// say so, in anybody's name.
    claim: Option<(String, DeviceKind)>,
    /// It is shown by its claim, since a Pond of another version did answer. It has proved no key,
    /// so nothing that we know about the device counts for it.
    foreign: bool,
    due: Instant,
    misses: u32,
    greeting: bool,
    /// Connections for transfers. While there are any, it is there.
    lines: usize,
}

#[derive(Default)]
pub struct Peers {
    seen: HashMap<PeerId, Seen>,
    visits: HashMap<String, Visit>,
}

/// An address that the user gave, now or earlier.
struct Visit {
    found: Option<PeerId>,
    due: Instant,
}

impl Peers {
    pub fn with_visits(addresses: &[String]) -> Self {
        let visit = |address: &String| {
            let visit = Visit {
                found: None,
                due: Instant::now(),
            };
            (address.clone(), visit)
        };
        Self {
            seen: HashMap::new(),
            visits: addresses.iter().map(visit).collect(),
        }
    }

    fn entry(&mut self, id: PeerId, is_known: bool) -> Option<&mut Seen> {
        if !self.seen.contains_key(&id) {
            // A flood of strangers never keeps a friend out.
            if self.seen.len() >= MOST {
                let hidden = self
                    .seen
                    .iter()
                    .find(|(_, seen)| !seen.shown && seen.lines == 0);
                let hidden = hidden.map(|(id, _)| *id);
                match hidden {
                    Some(hidden) => drop(self.seen.remove(&hidden)),
                    None if !is_known => return None,
                    None => {}
                }
            }
            self.seen.insert(
                id,
                Seen {
                    name: String::new(),
                    kind: DeviceKind::default(),
                    shown: false,
                    addresses: Vec::new(),
                    announced: false,
                    claim: None,
                    foreign: false,
                    due: Instant::now(),
                    misses: 0,
                    greeting: false,
                    lines: 0,
                },
            );
        }
        self.seen.get_mut(&id)
    }
}

impl Seen {
    /// Notes an address, in front if it is known to work. Otherwise it comes behind the one that
    /// is, and before those that may be stale.
    /// True if it wasn't known.
    fn note(&mut self, address: SocketAddr, works: bool) -> bool {
        let is_new = !self.addresses.contains(&address);
        if !works && !is_new {
            return false;
        }
        self.addresses.retain(|other| *other != address);
        let place = usize::from(!works && self.shown).min(self.addresses.len());
        self.addresses.insert(place, address);
        self.addresses.truncate(ADDRESSES);
        is_new
    }
}

/// Where discovery says that a device is.
pub struct Announcement {
    pub id: PeerId,
    pub addresses: Vec<SocketAddr>,
    pub name: String,
    pub kind: DeviceKind,
    /// Speaks our version.
    pub ours: bool,
}

impl Pond {
    pub fn announced(self: &Arc<Self>, announcement: Announcement) {
        if announcement.id == self.key.id {
            return;
        }
        {
            let state = &mut *lock(&self.state);
            let is_known = state.home.known(announcement.id).is_some();
            let Some(seen) = state.peers.entry(announcement.id, is_known) else {
                return;
            };
            seen.announced = true;
            seen.claim = (!announcement.ours).then_some((announcement.name, announcement.kind));
            // The best one is announced first, and has to end up in front.
            let addresses = with_loopback(announcement.addresses, &state.me.addresses);
            for address in addresses.into_iter().rev() {
                // Discovery tells the addresses of one interface after the other. A greeting under way
                // knows only the first of them, and those may lead nowhere, so it isn't waited for.
                if seen.note(address, false) {
                    seen.greeting = false;
                }
            }
            // It proves nothing, so it doesn't keep anybody on the pond who doesn't answer.
            if !seen.shown {
                seen.misses = 0;
            }
            // Something about it is new, and only it can say what.
            seen.due = Instant::now();
        }
        self.greet_those_due();
    }

    /// Discovery says that it left, which is true or a record that ran out. It is asked.
    pub fn unannounced(self: &Arc<Self>, id: PeerId) {
        {
            let state = &mut *lock(&self.state);
            let Some(seen) = state.peers.seen.get_mut(&id) else {
                return;
            };
            seen.announced = false;
            seen.misses = MISSES - 1;
            seen.due = Instant::now();
        }
        self.greet_those_due();
    }

    /// `id` proved its key and said hello, at `address`.
    fn met(
        &self,
        id: PeerId,
        hello: &Hello,
        (address, works): (SocketAddr, bool),
        always_tell: bool,
    ) {
        let state = &mut *lock(&self.state);
        let is_known = state.home.known(id).is_some();
        let Some(seen) = state.peers.entry(id, is_known) else {
            return;
        };
        seen.note(address, works);
        // Both sides do this. The one with the greater id is a little faster, so that one greeting
        // in each round does for both.
        let slower = if self.key.id < id {
            self.tuning.look / 4
        } else {
            Duration::ZERO
        };
        seen.due = Instant::now() + self.tuning.look + slower;
        seen.misses = 0;
        let is_news = !seen.shown
            || std::mem::take(&mut seen.foreign)
            || seen.name != hello.name
            || seen.kind != hello.kind;
        seen.name.clone_from(&hello.name);
        seen.kind = hello.kind;
        if is_news || always_tell {
            self.show(state, id, true);
        }
    }

    /// Tells the window about a device.
    fn show(&self, state: &mut State, id: PeerId, again: bool) {
        let Some(seen) = state.peers.seen.get_mut(&id) else {
            return;
        };
        if seen.shown && !again {
            return;
        }
        let known = state.home.known(id).filter(|_| !seen.foreign);
        seen.shown = true;
        let _ = self.events.try_send(Event::Peer(Peer {
            id,
            name: seen.name.clone(),
            kind: seen.kind,
            known: known.is_some(),
            always_accept: known.is_some_and(|known| known.always_accept),
        }));
    }

    /// Something that we remember about a device has changed.
    pub fn show_again(&self, state: &mut State, id: PeerId) {
        if state.peers.seen.get(&id).is_some_and(|seen| seen.shown) {
            self.show(state, id, true);
        }
    }

    fn missed(&self, id: PeerId, why: Unreached) {
        let state = &mut *lock(&self.state);
        let Some(seen) = state.peers.seen.get_mut(&id) else {
            return;
        };
        if why == Unreached::Version
            && let Some((name, kind)) = seen.claim.clone()
            // Never in place of one that has proved its key and may only be busy.
            && (seen.foreign || !seen.shown)
        {
            let is_news = !seen.shown || (&seen.name, seen.kind) != (&name, kind);
            (seen.name, seen.kind, seen.foreign) = (name, kind, true);
            seen.misses = 0;
            seen.due = Instant::now() + self.tuning.look;
            if is_news {
                self.show(state, id, true);
            }
            return;
        }
        seen.misses += 1;
        if why == Unreached::Wrong && seen.addresses.len() == 1 {
            // Somebody else lives there now.
            seen.misses = seen.misses.max(MISSES);
        }
        if seen.misses < MISSES {
            seen.due = Instant::now() + SOON;
            return;
        }
        let rounds = seen.misses - MISSES;
        seen.due = Instant::now() + Duration::from_secs((5 << rounds.min(3)).min(30));
        self.gone(state, id);
    }

    fn gone(&self, state: &mut State, id: PeerId) {
        let Some(seen) = state.peers.seen.get_mut(&id) else {
            return;
        };
        if seen.lines > 0 {
            return;
        }
        seen.foreign = false;
        if std::mem::replace(&mut seen.shown, false) {
            let _ = self.events.try_send(Event::Gone(id));
        }
        // Its addresses are still needed if something is to be sent there when it comes back.
        if !seen.announced && !state.is_sending_to(id) {
            state.peers.seen.remove(&id);
        }
    }

    /// Greets everybody whose turn it is. Returns at once.
    pub fn greet_those_due(self: &Arc<Self>) {
        if self.is_leaving() {
            return;
        }
        let now = Instant::now();
        let mut due = Vec::new();
        let mut visits = Vec::new();
        {
            let state = &mut *lock(&self.state);
            let peers = &mut state.peers;
            for (id, seen) in &mut peers.seen {
                if seen.due <= now && !seen.greeting && seen.lines == 0 {
                    seen.greeting = true;
                    due.push(*id);
                }
            }
            for (address, visit) in &mut peers.visits {
                let is_there = visit
                    .found
                    .is_some_and(|id| peers.seen.get(&id).is_some_and(|seen| seen.shown));
                if visit.due <= now && !is_there {
                    visit.due = now + REVISIT;
                    visits.push(address.clone());
                }
            }
        }
        for id in due {
            let pond = self.clone();
            thread::spawn(move || {
                let result = pond.greet(id, Instant::now() + GREETING);
                if let Err(why) = result {
                    pond.missed(id, why);
                }
                if let Some(seen) = lock(&pond.state).peers.seen.get_mut(&id) {
                    seen.greeting = false;
                }
            });
        }
        for address in visits {
            let pond = self.clone();
            thread::spawn(move || pond.visit(&address, false));
        }
    }

    /// Somewhere else, or just awake: whatever was true about the others may not be.
    pub fn look_again(self: &Arc<Self>) {
        {
            let state = &mut *lock(&self.state);
            for seen in state.peers.seen.values_mut() {
                seen.due = Instant::now();
                seen.misses = seen.misses.min(MISSES - 2);
            }
            for visit in state.peers.visits.values_mut() {
                visit.due = Instant::now();
            }
        }
        self.greet_those_due();
    }

    /// Whether it answered lately.
    pub fn is_here(&self, id: PeerId) -> bool {
        let state = lock(&self.state);
        state.peers.seen.get(&id).is_some_and(|seen| seen.shown)
    }

    /// Connects to a device that we have heard of, and exchanges hellos with it.
    pub fn greet(self: &Arc<Self>, id: PeerId, by: Instant) -> Result<(Channel, Hello), Unreached> {
        let addresses = lock(&self.state)
            .peers
            .seen
            .get(&id)
            .map(|seen| seen.addresses.clone())
            .unwrap_or_default();
        let (channel, address) = reach(&self.key, &addresses, by, |them| them == id)?;
        self.introduce(channel, address, by, false)
    }

    fn introduce(
        &self,
        mut channel: Channel,
        address: SocketAddr,
        by: Instant,
        always_tell: bool,
    ) -> Result<(Channel, Hello), Unreached> {
        let hello = self
            .say_hello(&channel)
            .and_then(|()| hear_hello(&mut channel, by))
            .map_err(|_| Unreached::Lost)?;
        if hello.leaving {
            return Err(Unreached::Lost);
        }
        self.met(channel.them, &hello, (address, true), always_tell);
        Ok((channel, hello))
    }

    fn say_hello(&self, channel: &Channel) -> crate::channel::Result<()> {
        let hello = {
            let state = lock(&self.state);
            Hello {
                name: state.me.name.clone(),
                kind: state.me.kind,
                port: self.tuning.told_port.unwrap_or(self.port),
                knows_you: state.home.known(channel.them).is_some(),
                leaving: self.is_leaving(),
            }
        };
        channel.voice.say(kind::HELLO, &hello.bytes())
    }

    /// Exchanges hellos with a device that called us from `from`. `None` if that was all it wanted.
    pub fn be_greeted(
        self: &Arc<Self>,
        channel: &mut Channel,
        mut from: SocketAddr,
        by: Instant,
    ) -> Option<Hello> {
        let hello = hear_hello(channel, by).ok()?;
        self.say_hello(channel).ok()?;
        let them = channel.them;
        if hello.leaving {
            let state = &mut *lock(&self.state);
            if let Some(seen) = state.peers.seen.get_mut(&them) {
                seen.announced = false;
                // If a transfer still says its last words, one more look is enough.
                seen.misses = MISSES - 1;
            }
            self.gone(state, them);
            return None;
        }
        from.set_port(hello.port);
        let is_shown = {
            let state = &mut *lock(&self.state);
            let seen = state.peers.seen.get(&them);
            seen.is_some_and(|seen| seen.shown && !seen.foreign)
        };
        if is_shown {
            self.met(them, &hello, (from, false), false);
        } else {
            // It can reach us. Whether we can reach it is another question, so it is asked.
            {
                let state = &mut *lock(&self.state);
                let is_known = state.home.known(them).is_some();
                if let Some(seen) = state.peers.entry(them, is_known) {
                    seen.note(from, false);
                    seen.due = Instant::now();
                    seen.misses = 0;
                }
            }
            self.greet_those_due();
        }
        Some(hello)
    }

    /// Shows a device that has something for us, whether or not we could call it back.
    pub fn show_guest(&self, id: PeerId, hello: &Hello, mut from: SocketAddr) {
        from.set_port(hello.port);
        self.met(id, hello, (from, false), false);
    }

    /// Counts a transfer's connection until the returned value is dropped.
    pub fn connected(self: &Arc<Self>, id: PeerId) -> Here {
        let is_counted = match lock(&self.state).peers.seen.get_mut(&id) {
            Some(seen) => {
                seen.lines += 1;
                true
            }
            None => false,
        };
        Here {
            pond: self.clone(),
            id,
            is_counted,
        }
    }

    /// Looks for a device at an address, and tells the window if `is_asked`.
    pub fn visit(self: &Arc<Self>, address: &str, is_asked: bool) {
        let by = Instant::now() + VISIT;
        let me = self.key.id;
        let found = reach(&self.key, &resolved(address), by, |them| them != me)
            .and_then(|(channel, at)| self.introduce(channel, at, by, is_asked));
        match found {
            Ok((channel, _)) => {
                let state = &mut *lock(&self.state);
                if is_asked {
                    state.home.visited(address);
                }
                let visit = Visit {
                    found: Some(channel.them),
                    due: Instant::now() + REVISIT,
                };
                state.peers.visits.insert(address.into(), visit);
            }
            Err(_) if is_asked => {
                let _ = self.events.try_send(Event::NotFound {
                    address: address.into(),
                });
            }
            Err(_) => {}
        }
    }

    /// Tells everybody who is there something new about us: a name, or that we are leaving.
    pub fn tell_everybody(self: &Arc<Self>, wait: bool) {
        let ids: Vec<_> = lock(&self.state)
            .peers
            .seen
            .iter()
            .filter(|(_, seen)| seen.shown && !seen.foreign)
            .map(|(id, _)| *id)
            .collect();
        let by = Instant::now() + GOODBYE;
        let (done, all_done) = std::sync::mpsc::channel::<()>();
        for id in ids {
            let (pond, done) = (self.clone(), done.clone());
            thread::spawn(move || {
                let _ = pond.greet(id, by);
                drop(done);
            });
        }
        drop(done);
        if wait {
            let _ = all_done.recv_timeout(GOODBYE);
        }
    }
}

/// A Pond on this very computer, as when two people share it, is called without the network in
/// between: a firewall treats a call to our own address like one from outside.
fn with_loopback(mut theirs: Vec<SocketAddr>, ours: &[SocketAddr]) -> Vec<SocketAddr> {
    let here = theirs
        .iter()
        .find(|theirs| ours.iter().any(|ours| ours.ip() == theirs.ip()));
    if let Some(port) = here.map(SocketAddr::port) {
        theirs.insert(0, (Ipv4Addr::LOCALHOST, port).into());
    }
    theirs
}

fn hear_hello(channel: &mut Channel, by: Instant) -> crate::channel::Result<Hello> {
    match channel.ear.hear(by)? {
        (kind::HELLO, body) => Hello::read(body).ok_or(Gone::Broke("a hello that makes no sense")),
        _ => Err(Gone::Broke("no hello")),
    }
}

/// See [`Pond::connected`].
pub struct Here {
    pond: Arc<Pond>,
    id: PeerId,
    is_counted: bool,
}

impl Drop for Here {
    fn drop(&mut self) {
        if let Some(seen) = lock(&self.pond.state).peers.seen.get_mut(&self.id)
            && self.is_counted
        {
            seen.lines = seen.lines.saturating_sub(1);
            // It was there until now, or it is why the connection ended.
            seen.due = Instant::now() + Duration::from_millis(500);
        }
    }
}

/// `host`, `host:port`, `[v6]:port` or a bare IPv6 address. Without a port, all that a Pond may
/// have are tried.
fn resolved(address: &str) -> Vec<SocketAddr> {
    let address = address.trim();
    let bare = address
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(address);
    // To Windows, no name is this computer.
    if bare.is_empty() {
        return Vec::new();
    }
    let is_v6 = bare.matches(':').count() > 1;
    if (!is_v6 || address.contains("]:"))
        && let Some((_, port)) = address.rsplit_once(':')
    {
        if port.parse::<u16>().is_err() {
            return Vec::new();
        }
        return address
            .to_socket_addrs()
            .map(Iterator::collect)
            .unwrap_or_default();
    }
    let first: Vec<SocketAddr> = (bare, PORT)
        .to_socket_addrs()
        .map(Iterator::collect)
        .unwrap_or_default();
    (0..PORTS)
        .flat_map(|step| {
            first.iter().map(move |address| {
                let mut address = *address;
                address.set_port(PORT + step);
                address
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pond_on_this_computer_is_called_without_the_network() {
        let addresses = |texts: &[&str]| -> Vec<SocketAddr> {
            texts.iter().map(|text| text.parse().unwrap()).collect()
        };
        let ours = addresses(&["10.0.0.7:47800"]);
        let elsewhere = addresses(&["10.0.0.8:47801"]);
        assert_eq!(with_loopback(elsewhere.clone(), &ours), elsewhere);
        assert_eq!(
            with_loopback(addresses(&["10.0.0.7:47801"]), &ours),
            addresses(&["127.0.0.1:47801", "10.0.0.7:47801"])
        );
    }

    #[test]
    fn an_address_is_read_as_people_write_it() {
        let one = |text: &str| {
            resolved(text)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(one("10.0.0.7:5000"), ["10.0.0.7:5000"]);
        assert_eq!(one("[::1]:5000"), ["[::1]:5000"]);
        let ports = one(" 10.0.0.7 ");
        assert_eq!(ports.len(), usize::from(PORTS));
        assert_eq!(ports[0], "10.0.0.7:47800");
        assert_eq!(one("fe80::1")[0], "[fe80::1]:47800");
        assert_eq!(one("[fe80::1]")[0], "[fe80::1]:47800");
        for nonsense in [
            "",
            " ",
            "[]",
            ":",
            "10.0.0.7:port",
            "10.0.0.7:99999",
            "[",
            "::::",
        ] {
            assert_eq!(one(nonsense), [""; 0], "{nonsense:?}");
        }
    }
}

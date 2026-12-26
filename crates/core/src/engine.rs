//! What all the parts share, the commands, and the start and end of it all.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use async_channel::Sender;
use socket2::{Domain, Protocol, Socket, Type};

use crate::api::{Command, Event, Failure, Link, Me, PeerId, TransferId, Trouble};
use crate::channel::{self, Key};
use crate::dial::reach;
use crate::discovery::{self, Discovery};
use crate::home::Home;
use crate::manifest::Offer;
use crate::peers::{PORTS, Peers};
use crate::receiving::{self, Receiving};
use crate::sending::{Sending, Turn};
use crate::strangers::{Place, Strangers};
use crate::wire::{Ending, kind, read_transfer};
use crate::words::Pair;
use crate::{Config, Tuning, device, lock, names};

/// Where a Pond answers, if it can.
pub const PORT: u16 = 47800;

/// How many callers may be shaking hands, or have said nothing yet. More push out the oldest.
const CALLERS: usize = 32;
/// How many questions a device that we know may have open.
const ASKING_KNOWN: usize = 16;
/// How many transfers are remembered after they are over.
const REMEMBERED: usize = 256;
/// How long a caller that said hello has for what it wants.
const WANTS: Duration = Duration::from_secs(10);
/// How long our own computer may take to answer us.
const OWN: Duration = Duration::from_secs(1);
/// How often to look for changes in the network.
const NETWORK: Duration = Duration::from_secs(4);
/// How long leaving waits for last words to be heard.
const LAST_WORDS: Duration = Duration::from_millis(1500);
/// And for files that are just getting their names, or being cleared away. A disk with much still to
/// write can take a while for that.
const LAST_FILES: Duration = Duration::from_secs(20);

pub struct Pond {
    pub key: Arc<Key>,
    pub port: u16,
    pub tuning: Tuning,
    pub events: Sender<Event>,
    /// Locked before any part of a transfer, never after one.
    pub state: Mutex<State>,
    callers: Mutex<VecDeque<(u64, TcpStream)>>,
    next_caller: AtomicU64,
    pub strangers: Strangers,
    /// Held while room on a disk is given away, so that no two transfers get the same. Locked
    /// before the state.
    reserving: Mutex<()>,
    /// Devices that we are asking for the first time.
    turns: Mutex<HashSet<PeerId>>,
    turned: Condvar,
    leaving: AtomicBool,
}

/// The transfer that an offer is about. Otherwise what to answer, if anything.
pub type Admission = Result<Arc<Receiving>, Option<Ending>>;

pub struct State {
    pub home: Home,
    pub me: Me,
    /// What we are called when the user hasn't said.
    default_name: String,
    pub peers: Peers,
    sendings: HashMap<TransferId, Arc<Sending>>,
    receivings: HashMap<TransferId, Arc<Receiving>>,
    /// Transfers with files that have no name yet, or are still to be cleared away.
    unfinished: HashSet<TransferId>,
    discovery: Option<Discovery>,
    trouble: Trouble,
}

impl State {
    /// Whether there is something on its way to this device, with or without a connection.
    pub fn is_sending_to(&self, id: PeerId) -> bool {
        self.sendings.values().any(|sending| sending.to == id)
    }

    /// The transfer that an offer goes on with, or `Err` if somebody else's has its id. `None` for
    /// a new one.
    fn earlier(&self, from: PeerId, offer: &Offer) -> Option<Admission> {
        match self.receivings.get(&offer.transfer) {
            Some(earlier) if earlier.is_same(from, offer.digest) => Some(Ok(earlier.clone())),
            None if !self.sendings.contains_key(&offer.transfer) => None,
            _ => Some(Err(None)),
        }
    }
}

pub fn start(config: Config, tuning: Tuning) -> io::Result<Link> {
    let (home, key) = Home::open(&config.home)?;
    let (listener, port) = listen(config.port)?;
    let (commands, commanded) = async_channel::unbounded();
    let (events, seen) = async_channel::unbounded();
    // Asking the system for its name and model takes a moment that the window needn't wait for.
    thread::spawn(move || {
        let default_name = config
            .name
            .map_or_else(device::name, |name| names::device(&name));
        let me = Me {
            id: key.id,
            name: home.settings.name.clone().unwrap_or(default_name.clone()),
            kind: device::kind(),
            folder: home.settings.folder.clone().unwrap_or(config.folder),
            addresses: discovery::addresses(port),
        };
        let peers = Peers::with_visits(&home.settings.visits);
        let _ = events.try_send(Event::Me(me.clone()));
        let pond = Arc::new(Pond {
            key: Arc::new(key),
            port,
            tuning,
            events,
            state: Mutex::new(State {
                home,
                me,
                default_name,
                peers,
                sendings: HashMap::new(),
                receivings: HashMap::new(),
                unfinished: HashSet::new(),
                discovery: None,
                trouble: Trouble::Fine,
            }),
            callers: Mutex::default(),
            next_caller: AtomicU64::new(0),
            strangers: Strangers::default(),
            reserving: Mutex::default(),
            turns: Mutex::default(),
            turned: Condvar::new(),
            leaving: AtomicBool::new(false),
        });
        let door = pond.clone();
        let door = thread::spawn(move || door.answer_calls(&listener));
        let keeper = pond.clone();
        let discovers = config.discovery;
        let keeper = thread::spawn(move || keeper.keep(discovers));
        // Ends with `Leave`, or when nobody can command any more.
        while let Ok(command) = commanded.recv_blocking() {
            if command == Command::Leave {
                break;
            }
            pond.obey(command);
        }
        commanded.close();
        pond.leave(door, keeper);
    });
    Ok(Link {
        commands,
        events: seen,
    })
}

/// Opens our port, for IPv4 and IPv6 at once.
fn listen(port: Option<u16>) -> io::Result<(TcpListener, u16)> {
    let ports = match port {
        Some(port) => vec![port],
        None => (PORT..PORT + PORTS).chain([0]).collect(),
    };
    let mut result = Err(io::ErrorKind::AddrInUse.into());
    for port in ports {
        result = bind(Ipv6Addr::UNSPECIFIED.into(), port)
            .or_else(|_| bind(Ipv4Addr::UNSPECIFIED.into(), port));
        if result.is_ok() {
            break;
        }
    }
    let listener = result?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

fn bind(ip: IpAddr, port: u16) -> io::Result<TcpListener> {
    let address = SocketAddr::new(ip, port);
    let socket = Socket::new(
        Domain::for_address(address),
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    if address.is_ipv6() {
        socket.set_only_v6(false)?;
    }
    // So that a restart gets the same port. Windows gives it to a restart anyway, but would also
    // share it with others.
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    #[cfg(windows)]
    crate::on_windows::share_with_nobody(&socket)?;
    socket.bind(&address.into()).map_err(|error| {
        // So Windows says that somebody else has the port for one of the two protocols.
        if cfg!(windows) && error.kind() == io::ErrorKind::PermissionDenied {
            io::ErrorKind::AddrInUse.into()
        } else {
            error
        }
    })?;
    socket.listen(128)?;
    Ok(socket.into())
}

impl Pond {
    pub fn is_leaving(&self) -> bool {
        self.leaving.load(Ordering::Acquire)
    }

    fn obey(self: &Arc<Self>, command: Command) {
        match command {
            Command::Send {
                transfer,
                to,
                paths,
            } => {
                let sending = Arc::new(Sending::new(self, transfer, to, paths));
                {
                    let state = &mut *lock(&self.state);
                    if state.sendings.contains_key(&transfer)
                        || state.receivings.contains_key(&transfer)
                    {
                        return;
                    }
                    state.sendings.insert(transfer, sending.clone());
                }
                let pond = self.clone();
                thread::spawn(move || {
                    sending.run(&pond);
                    lock(&pond.state).sendings.remove(&transfer);
                });
            }
            Command::Answer { transfer, answer } => {
                let receiving = lock(&self.state).receivings.get(&transfer).cloned();
                if let Some(receiving) = receiving {
                    receiving.answer(self, answer);
                }
            }
            Command::Cancel { transfer } => {
                let (sending, receiving) = {
                    let state = lock(&self.state);
                    (
                        state.sendings.get(&transfer).cloned(),
                        state.receivings.get(&transfer).cloned(),
                    )
                };
                if let Some(sending) = sending {
                    sending.cancel();
                    self.turned.notify_all();
                }
                if let Some(receiving) = receiving {
                    receiving.cancel(self);
                }
            }
            Command::Visit { address } => {
                let pond = self.clone();
                thread::spawn(move || pond.visit(&address, true));
            }
            Command::Rename { name } => {
                {
                    let state = &mut *lock(&self.state);
                    let is_name = !names::clean(&name).trim().is_empty();
                    state.home.settings.name = is_name.then(|| names::device(&name));
                    let name = state.home.settings.name.as_ref();
                    state.me.name = name.unwrap_or(&state.default_name).clone();
                    state.home.save();
                    if let Some(discovery) = &state.discovery {
                        discovery.announce(&state.me, self.port);
                    }
                    let _ = self.events.try_send(Event::Me(state.me.clone()));
                }
                self.tell_everybody(false);
            }
            Command::SaveTo { folder } => {
                let state = &mut *lock(&self.state);
                state.home.settings.folder = Some(folder.clone());
                state.home.save();
                state.me.folder = folder;
                let _ = self.events.try_send(Event::Me(state.me.clone()));
            }
            Command::StopAlwaysAccepting { peer } => {
                let state = &mut *lock(&self.state);
                state.home.ask_again(peer);
                self.show_again(state, peer);
            }
            // Handled by whoever takes the commands.
            Command::Leave => {}
        }
    }

    /// Sets `needed` bytes aside on the disk under `folder`. Those that other transfers still have
    /// to write there are theirs.
    pub fn reserve(&self, by: &Receiving, folder: &Path, needed: u64) -> Result<(), Failure> {
        let _one_at_a_time = lock(&self.reserving);
        let (Some(disk), Some(room)) = (device::disk(folder), device::room(folder)) else {
            return Ok(());
        };
        let promised: u64 = lock(&self.state)
            .receivings
            .values()
            .map(|receiving| receiving.promised(disk))
            .sum();
        let free = room.saturating_sub(promised);
        if free < needed {
            return Err(Failure::NoRoom { needed, free });
        }
        by.reserved(disk);
        Ok(())
    }

    pub fn knows(&self, id: PeerId) -> bool {
        lock(&self.state).home.known(id).is_some()
    }

    /// The user accepted a file from this device, or it accepted one from us.
    pub fn remember(&self, id: PeerId, always_accept: bool) {
        let state = &mut *lock(&self.state);
        let before = state.home.known(id);
        state.home.remember(id, always_accept);
        if before != state.home.known(id) {
            self.show_again(state, id);
        }
    }

    /// The user stopped the first transfer to this device, perhaps because it is somebody else.
    pub fn forget(&self, id: PeerId) {
        let state = &mut *lock(&self.state);
        state.home.forget(id);
        self.show_again(state, id);
    }

    pub fn note_unfinished(&self, id: TransferId, staging: &Path) {
        let state = &mut *lock(&self.state);
        state.unfinished.insert(id);
        state.home.note_unfinished(id, staging);
    }

    pub fn finished(&self, id: TransferId) {
        let state = &mut *lock(&self.state);
        state.unfinished.remove(&id);
        state.home.finished(id);
    }

    fn answer_calls(self: &Arc<Self>, listener: &TcpListener) {
        loop {
            let call = listener.accept();
            if self.is_leaving() {
                return;
            }
            match call {
                Ok((tcp, from)) => {
                    let pond = self.clone();
                    // Before its thread starts, or a crowd wouldn't stand in the order it came.
                    let Some(caller) = Caller::enter(self, &tcp) else {
                        continue;
                    };
                    // Without a thread to spare, the caller tries again.
                    let _ =
                        thread::Builder::new().spawn(move || pond.answer_call(tcp, from, caller));
                }
                // Out of descriptors, most likely. Some come back when transfers end.
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    fn answer_call(self: &Arc<Self>, tcp: TcpStream, from: SocketAddr, caller: Caller) {
        let by = Instant::now() + self.tuning.handshake;
        let Ok(mut channel) = channel::answer(tcp, &self.key, by) else {
            return;
        };
        if channel.them == self.key.id {
            return;
        }
        // An IPv4 caller at our IPv6 socket has its address wrapped.
        let from = SocketAddr::new(from.ip().to_canonical(), from.port());
        let Some(hello) = self.be_greeted(&mut channel, from, by) else {
            return;
        };
        let wants = Instant::now() + WANTS.min(self.tuning.silence);
        match channel.ear.hear(wants) {
            Ok((kind::COMMIT, body)) => {
                let Ok(commitment) = body.try_into() else {
                    return;
                };
                drop(caller);
                receiving::receive(self, channel, commitment, &hello, from);
            }
            Ok((kind::WITHDRAW, body)) => {
                let Some(id) = read_transfer(body) else {
                    return;
                };
                let receiving = lock(&self.state).receivings.get(&id).cloned();
                if let Some(receiving) = receiving {
                    receiving.withdrawn(self, channel.them);
                }
            }
            Ok((kind::ABOUT, body)) => {
                let Some(id) = read_transfer(body) else {
                    return;
                };
                let sending = lock(&self.state).sendings.get(&id).cloned();
                // Whose it is isn't told to anybody else.
                let ending = match sending.filter(|sending| sending.to == channel.them) {
                    Some(sending) => sending.is_cancelled().then_some(Ending::Cancelled),
                    None => Some(Ending::Lost),
                };
                let _ = match ending {
                    Some(ending) => channel.voice.say(kind::END, &ending.bytes()),
                    None => channel.voice.say(kind::STILL, &[]),
                };
            }
            _ => {}
        }
    }

    /// Asks the sender of a transfer that has no connection whether there is more to come. It may
    /// have given up while we slept, or have been restarted and know nothing of it.
    fn ask_about(self: &Arc<Self>, receiving: &Receiving) {
        let by = Instant::now() + WANTS.min(self.tuning.silence);
        let Ok((mut channel, _)) = self.greet(receiving.from(), by) else {
            return;
        };
        if channel.voice.say(kind::ABOUT, &receiving.id.0).is_ok()
            && let Ok((kind::END, body)) = channel.ear.hear(by)
            && let Some(ending) = Ending::read(body)
        {
            receiving.given_up(self, &ending);
        }
    }

    /// See [`State::earlier`].
    pub fn earlier(&self, from: PeerId, offer: &Offer) -> Option<Admission> {
        lock(&self.state).earlier(from, offer)
    }

    pub fn always_accepts(&self, from: PeerId) -> bool {
        let known = lock(&self.state).home.known(from);
        known.is_some_and(|known| known.always_accept)
    }

    /// A new transfer. Its question needs a place if it shows `words`.
    pub fn receiving(
        &self,
        from: PeerId,
        offer: Offer,
        words: Option<Pair>,
        place: Option<Place>,
    ) -> Admission {
        let state = &mut *lock(&self.state);
        // Another connection can have brought it in the meantime.
        if let Some(earlier) = state.earlier(from, &offer) {
            return earlier;
        }
        if self.is_leaving() {
            return Err(None);
        }
        let accepted = state
            .home
            .known(from)
            .is_some_and(|known| known.always_accept);
        let is_theirs = |receiving: &&Arc<Receiving>| receiving.from() == from;
        let theirs = state.receivings.values().filter(is_theirs);
        if theirs.filter(|theirs| theirs.is_asking()).count() >= ASKING_KNOWN {
            return Err(Some(Ending::Busy));
        }
        if state.receivings.len() >= REMEMBERED {
            let mut over: Vec<_> = state
                .receivings
                .values()
                .filter_map(|receiving| Some((receiving.over_since()?, receiving.id)))
                .collect();
            over.sort_unstable_by_key(|(since, _)| *since);
            if let Some((_, oldest)) = over.first() {
                state.receivings.remove(oldest);
            }
        }
        let id = offer.transfer;
        let words = words.filter(|_| !accepted);
        let receiving = Arc::new(Receiving::new(self, from, offer, words, place, accepted));
        state.receivings.insert(id, receiving.clone());
        receiving.announce();
        Ok(receiving)
    }

    /// Waits until no other question to `to` is open, if we have never met.
    pub fn wait_for_turn(
        self: &Arc<Self>,
        to: PeerId,
        is_cancelled: impl Fn() -> bool,
    ) -> Option<Turn> {
        while !self.knows(to) && !is_cancelled() {
            let mut turns = lock(&self.turns);
            if turns.insert(to) {
                drop(turns);
                return Some(Turn {
                    pond: self.clone(),
                    to,
                });
            }
            let _ = self.turned.wait_timeout(turns, Duration::from_millis(500));
        }
        None
    }

    pub fn give_turn_back(&self, to: PeerId) {
        lock(&self.turns).remove(&to);
        self.turned.notify_all();
    }

    /// Once a second: greets, forgets, and watches the network.
    fn keep(self: &Arc<Self>, discovers: bool) {
        if discovers {
            self.discover();
        }
        let mut network = None::<Instant>;
        let mut looks = 0_u32;
        let mut addresses = lock(&self.state).me.addresses.clone();
        let mut clock = SystemTime::now();
        while !self.is_leaving() {
            thread::park_timeout(Duration::from_secs(1));
            let receivings: Vec<_> = lock(&self.state).receivings.values().cloned().collect();
            let over: Vec<_> = receivings
                .iter()
                .filter(|receiving| receiving.expire(self))
                .collect();
            if !over.is_empty() {
                let state = &mut *lock(&self.state);
                for receiving in over {
                    state.receivings.remove(&receiving.id);
                }
            }
            for receiving in receivings {
                if receiving.is_abandoned() && self.is_here(receiving.from()) {
                    let pond = self.clone();
                    thread::spawn(move || pond.ask_about(&receiving));
                }
            }
            self.greet_those_due();
            // The wall clock goes on while the computer sleeps.
            let slept = clock
                .elapsed()
                .is_ok_and(|gone| gone > Duration::from_secs(10));
            clock = SystemTime::now();
            if !slept && network.is_some_and(|network| network.elapsed() < NETWORK) {
                continue;
            }
            network = Some(Instant::now());
            let now = discovery::addresses(self.port);
            let is_new = now != addresses;
            if is_new {
                addresses.clone_from(&now);
                let state = &mut *lock(&self.state);
                state.me.addresses = now;
                let _ = self.events.try_send(Event::Me(state.me.clone()));
            }
            // While all is well, now and then is enough.
            let is_due = is_new || slept || looks.is_multiple_of(8) || self.is_in_trouble();
            looks += 1;
            if discovers && !self.tuning.loopback && is_due && self.watch(slept) {
                self.discover();
            }
            if is_new || slept {
                self.look_again();
            }
        }
    }

    /// Looks whether others can be found at all, and tells the window about a change. True if
    /// discovery has to start afresh.
    fn watch(&self, slept: bool) -> bool {
        let is_running = lock(&self.state).discovery.is_some();
        let trouble = if discovery::addresses(self.port).is_empty() {
            Trouble::Offline
        } else if !is_running || !discovery::can_ask() {
            Trouble::CantLook
        } else if !self.can_be_called() {
            Trouble::Walled
        } else {
            Trouble::Fine
        };
        let state = &mut *lock(&self.state);
        let before = std::mem::replace(&mut state.trouble, trouble.clone());
        if before != trouble {
            let _ = self.events.try_send(Event::Trouble(trouble.clone()));
        }
        // Discovery asks less and less often. After it couldn't be heard, it has to start again.
        !is_running || slept || (trouble == Trouble::Fine && before != trouble)
    }

    /// Whether others can call us, as far as we can tell from here. A firewall on this computer
    /// treats a call to its own address on the network like one from outside. It may let the call
    /// through and only keep it from us, so nothing less than a handshake will do.
    fn can_be_called(&self) -> bool {
        #[cfg(windows)]
        if crate::on_windows::lets_callers_in(self.port) == Some(false) {
            return false;
        }
        let mut addresses = discovery::addresses(self.port);
        addresses.retain(SocketAddr::is_ipv4);
        addresses.is_empty() || reach(&self.key, &addresses, Instant::now() + OWN, |_| true).is_ok()
    }

    fn is_in_trouble(&self) -> bool {
        lock(&self.state).trouble != Trouble::Fine
    }

    fn discover(self: &Arc<Self>) {
        let before = lock(&self.state).discovery.take();
        if let Some(before) = before {
            before.stop(self.key.id);
        }
        let me = lock(&self.state).me.clone();
        let discovery = Discovery::start(self, &me);
        lock(&self.state).discovery = discovery;
    }

    /// Ends all transfers, says goodbye to everybody, and lets go of the home.
    fn leave(self: &Arc<Self>, door: thread::JoinHandle<()>, keeper: thread::JoinHandle<()>) {
        self.leaving.store(true, Ordering::Release);
        // The door waits for a caller, and closes when it sees that we are leaving.
        let local = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), self.port);
        if TcpStream::connect_timeout(&local, Duration::from_secs(1)).is_ok() {
            let _ = door.join();
        }
        keeper.thread().unpark();
        let _ = keeper.join();
        let (sendings, receivings, discovery) = {
            let state = &mut *lock(&self.state);
            (
                state.sendings.values().cloned().collect::<Vec<_>>(),
                state.receivings.values().cloned().collect::<Vec<_>>(),
                state.discovery.take(),
            )
        };
        for sending in &sendings {
            sending.cancel();
        }
        self.turned.notify_all();
        for receiving in &receivings {
            receiving.cancel(self);
        }
        self.tell_everybody(true);
        if let Some(discovery) = discovery {
            discovery.stop(self.key.id);
        }
        let started = Instant::now();
        loop {
            let has_files = !lock(&self.state).unfinished.is_empty();
            let patience = if has_files { LAST_FILES } else { LAST_WORDS };
            let is_quiet = !has_files
                && sendings.iter().all(|sending| sending.is_quiet())
                && receivings.iter().all(|receiving| receiving.is_quiet());
            if is_quiet || started.elapsed() > patience {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        lock(&self.state).home.close();
        self.events.close();
    }
}

/// A caller that hasn't said what it wants. Somebody who opens many connections and says nothing
/// only pushes out their own.
struct Caller {
    pond: Arc<Pond>,
    number: u64,
}

impl Caller {
    fn enter(pond: &Arc<Pond>, tcp: &TcpStream) -> Option<Self> {
        let tcp = tcp.try_clone().ok()?;
        let number = pond.next_caller.fetch_add(1, Ordering::Relaxed);
        let mut callers = lock(&pond.callers);
        callers.push_back((number, tcp));
        if callers.len() > CALLERS
            && let Some((_, oldest)) = callers.pop_front()
        {
            channel::hang_up(&oldest);
        }
        Some(Self {
            pond: pond.clone(),
            number,
        })
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        lock(&self.pond.callers).retain(|(number, _)| *number != self.number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seen red on Windows: both had it, and calls to one Pond came to the other. So the one that
    /// was to end never woke its own door, and stayed for ever.
    #[test]
    fn two_ponds_on_one_computer_never_have_the_same_port() {
        let ways = [Ipv6Addr::UNSPECIFIED.into(), Ipv4Addr::UNSPECIFIED.into()];
        for first in ways {
            for second in ways {
                // A Mac lets both have it in this order. Nobody gets there: each Pond asks for both
                // protocols first, and then the next one is refused.
                if cfg!(not(windows)) && first == ways[1] && second == ways[0] {
                    continue;
                }
                let Ok(one) = bind(first, 0) else { continue };
                let port = one.local_addr().unwrap().port();
                let error = bind(second, port).expect_err("it is taken");
                assert_eq!(
                    error.kind(),
                    io::ErrorKind::AddrInUse,
                    "{first}, then {second}"
                );
            }
        }
    }
}

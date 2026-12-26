//! Our side of a transfer that we started, from the paths to the last word about it.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::api::{Contents, Event, Failure, Outcome, PeerId, TransferId};
use crate::channel::{BODY, Ear, Gone, Line};
use crate::dial::Unreached;
use crate::engine::Pond;
use crate::lock;
use crate::manifest::Load;
use crate::outflow::{self, Flow, Trail};
use crate::story::Story;
use crate::wire::{Ending, Point, kind, read_words};
use crate::words::{self, Pair};

/// How long connecting and greeting may take, for one attempt.
const REACH: Duration = Duration::from_secs(4);
/// The first pause between two attempts. Each further one is longer.
const SOON: Duration = Duration::from_millis(200);
/// How long to try to tell the receiver of a cancelled transfer that it won't be continued.
const WITHDRAW: Duration = Duration::from_secs(10);
/// So often may the words change during one sending, as they do when the receiver is restarted
/// before it has answered. Each time they do, somebody in the middle has a new guess at them.
const GUESSES: u32 = 4;
/// How often to look whether bytes still arrive.
const LOOK: Duration = Duration::from_millis(500);

pub struct Sending {
    pub id: TransferId,
    pub to: PeerId,
    paths: Vec<PathBuf>,
    story: Arc<Story>,
    going: Mutex<Going>,
    changed: Condvar,
}

#[derive(Default)]
struct Going {
    cancelled: bool,
    /// The window knows that it has begun.
    told: bool,
    line: Option<Arc<Line>>,
}

/// What lasts from one connection to the next.
struct Trip {
    load: Load,
    offer: Vec<u8>,
    trail: Trail,
    /// The words, from the last connection on which the receiver wanted some. It goes on showing
    /// them, whatever happens to the connection.
    words: Option<Pair>,
    /// Those that the window shows.
    told: Option<Pair>,
    guesses: u32,
    /// We knew the receiver, or it has accepted, so words aren't needed.
    trusted: bool,
    /// It is known only since it accepted this.
    first: bool,
    /// The receiver may know of this transfer.
    offered: bool,
    accepted: bool,
    /// Everything went out at least once.
    whole: bool,
    /// The wanted device has answered before.
    met: bool,
    /// The receiver heard our last word, or we have heard its.
    settled: bool,
}

/// One connection, once both sides have said hello.
struct Call<'a> {
    line: &'a Line,
    ear: &'a mut Ear,
    handshake: &'a [u8],
    /// The one that we have committed to, until it is revealed.
    nonce: Option<[u8; 32]>,
}

enum Next {
    Over(Outcome),
    /// The connection was lost, or never made.
    Again,
    /// The other side has too much to ask already.
    Busy,
}

impl Next {
    fn failed(failure: Failure) -> Self {
        Self::Over(Outcome::Failed(failure))
    }

    fn broke(what: &str) -> Self {
        Self::failed(Failure::Other(format!("The other device sent {what}")))
    }
}

impl From<Gone> for Next {
    fn from(gone: Gone) -> Self {
        match gone {
            Gone::Lost => Self::Again,
            Gone::Version => Self::failed(Failure::Version),
            Gone::Broke(what) => Self::broke(what),
        }
    }
}

impl Sending {
    pub fn new(pond: &Pond, id: TransferId, to: PeerId, paths: Vec<PathBuf>) -> Self {
        Self {
            id,
            to,
            paths,
            story: Arc::new(Story::new(id, 0, pond.events.clone())),
            going: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    /// The window hears of it at once. The other side is told behind the scenes.
    pub fn cancel(&self) {
        let mut going = lock(&self.going);
        going.cancelled = true;
        if let Some(line) = &going.line {
            line.part(Ending::Cancelled);
        }
        // A story has a beginning, even if it is cancelled before it was measured up.
        self.tell_sending(&mut going, Contents::default());
        self.story.end(Outcome::Cancelled { by_us: true });
        self.changed.notify_all();
    }

    /// Nobody has to hear of it any more.
    pub fn is_quiet(&self) -> bool {
        lock(&self.going).line.is_none()
    }

    pub fn is_cancelled(&self) -> bool {
        lock(&self.going).cancelled
    }

    pub fn run(&self, pond: &Arc<Pond>) {
        let load = match Load::measure(&self.paths, || self.is_cancelled()) {
            Ok(load) => load,
            Err(failure) => {
                self.tell_sending(&mut lock(&self.going), Contents::default());
                self.story.end(Outcome::Failed(failure));
                return;
            }
        };
        self.story.measured(load.manifest.total);
        self.tell_sending(&mut lock(&self.going), load.manifest.contents());
        let mut trip = Trip {
            offer: load.manifest.bytes(self.id),
            load,
            trail: Trail::default(),
            words: None,
            told: None,
            guesses: 0,
            trusted: false,
            first: false,
            offered: false,
            accepted: false,
            whole: false,
            met: false,
            settled: false,
        };
        // On first contact the receiver takes one question at a time, so the next waits here.
        let mut turn = pond.wait_for_turn(self.to, || self.is_cancelled());
        let mut since = Instant::now();
        let mut pause = SOON;
        while !self.is_cancelled() {
            let before = since;
            let next = self.attempt(pond, &mut trip, &mut since, &mut turn);
            if self.is_cancelled() {
                break;
            }
            if since != before {
                // It was there, so it may be again in a moment.
                pause = SOON;
            }
            let patience = match next {
                Next::Over(outcome) => {
                    self.story.end(outcome);
                    return;
                }
                Next::Busy => {
                    pause = Duration::from_secs(1);
                    pond.tuning.lost
                }
                Next::Again if trip.accepted => pond.tuning.lost,
                Next::Again => pond.tuning.unasked,
            };
            if trip.accepted {
                self.story.stalled();
            }
            if since.elapsed() > patience {
                self.story.end(Outcome::Failed(Failure::Lost));
                return;
            }
            let going = lock(&self.going);
            if !going.cancelled {
                let _ = self.changed.wait_timeout(going, pause);
            }
            pause = (pause * 3 / 2).min(Duration::from_secs(2));
        }
        drop(turn);
        if trip.first && !pond.is_leaving() {
            pond.forget(self.to);
        }
        if trip.offered && !trip.settled {
            self.withdraw(pond);
        }
    }

    fn tell_sending(&self, going: &mut Going, contents: Contents) {
        if std::mem::replace(&mut going.told, true) {
            return;
        }
        self.story.tell(Event::Sending {
            transfer: self.id,
            to: self.to,
            contents,
        });
    }

    /// One connection, from calling to the end of it.
    fn attempt(
        &self,
        pond: &Arc<Pond>,
        trip: &mut Trip,
        since: &mut Instant,
        turn: &mut Option<Turn>,
    ) -> Next {
        let by = Instant::now() + REACH;
        trip.trusted |= pond.knows(self.to);
        let channel = match pond.greet(self.to, by) {
            Ok((channel, _)) => channel,
            // After it was there once, whoever answers now only has its old address.
            Err(Unreached::Wrong) if !trip.met => return Next::failed(Failure::WrongDevice),
            Err(Unreached::Version) => return Next::failed(Failure::Version),
            Err(_) => return Next::Again,
        };
        trip.met = true;
        // Ours is fixed before the receiver tells its own, so neither side can choose the words.
        let mut nonce = [0; 32];
        if getrandom::fill(&mut nonce).is_err()
            || channel
                .voice
                .say(kind::COMMIT, blake3::hash(&nonce).as_bytes())
                .is_err()
        {
            return Next::Again;
        }
        let mut ear = channel.ear;
        let story = self.story.clone();
        let look = move |_: &_| story.look().then_some(LOOK);
        let line = Line::new(channel.voice, pond.tuning.silence, look);
        {
            let mut going = lock(&self.going);
            if going.cancelled {
                line.part(Ending::Cancelled);
            }
            going.line = Some(line.clone());
        }
        let _here = pond.connected(self.to);
        let mut call = Call {
            line: &line,
            ear: &mut ear,
            handshake: &channel.handshake,
            nonce: Some(nonce),
        };
        let next = self.converse(pond, trip, since, turn, &mut call);
        let was_heard = line.close(&mut ear, None);
        lock(&self.going).line = None;
        trip.settled = was_heard || matches!(next, Next::Over(_));
        next
    }

    fn converse(
        &self,
        pond: &Arc<Pond>,
        trip: &mut Trip,
        since: &mut Instant,
        turn: &mut Option<Turn>,
        call: &mut Call,
    ) -> Next {
        let line = call.line;
        trip.offered = true;
        for part in trip.offer.chunks(BODY) {
            if line.is_parting() || line.voice.say(kind::OFFER, part).is_err() {
                return Next::Again;
            }
        }
        if line.voice.say(kind::OFFERED, &[]).is_err() {
            return Next::Again;
        }
        loop {
            let (kind, body) = match call.ear.hear(Instant::now() + pond.tuning.silence) {
                Ok(heard) => heard,
                Err(gone) => return gone.into(),
            };
            // Only a word from it counts. One that hangs up on each offer isn't called for ever.
            *since = Instant::now();
            match kind {
                kind::STILL => {}
                kind::NONCE => {
                    let Ok(theirs) = body.try_into() else {
                        return Next::broke("half a nonce");
                    };
                    let Some(ours) = call.nonce.take() else {
                        return Next::broke("a second nonce");
                    };
                    if trip.guesses == GUESSES {
                        return Next::failed(Failure::Lost);
                    }
                    trip.guesses += 1;
                    trip.words = Some(words::pair(call.handshake, &ours, theirs));
                    if line.voice.say(kind::REVEAL, &ours).is_err() {
                        return Next::Again;
                    }
                }
                kind::ASKING => {
                    let Some(shown) = read_words(body) else {
                        return Next::broke("words that aren't");
                    };
                    trip.trusted |= pond.knows(self.to);
                    // It may say that we have met, but only we know whether we have. And we never
                    // show words that only the other side has worked out.
                    if shown.is_none() && !trip.trusted || shown.is_some() && shown != trip.words {
                        return Next::failed(Failure::WrongDevice);
                    }
                    if std::mem::take(&mut trip.accepted) {
                        // It said yes before, so it was restarted, and has nothing any more.
                        trip.whole = false;
                        self.story.begins_again(Event::Sending {
                            transfer: self.id,
                            to: self.to,
                            contents: trip.load.manifest.contents(),
                        });
                    }
                    if shown.is_some() {
                        self.tell_words(trip);
                    }
                }
                kind::ACCEPT => {
                    let Some(point) = Point::read(body).filter(|point| is_in(point, &trip.load))
                    else {
                        return Next::broke("a place that isn't there");
                    };
                    if !trip.accepted {
                        trip.trusted |= pond.knows(self.to);
                        if !trip.trusted && trip.words.is_none() {
                            return Next::failed(Failure::WrongDevice);
                        }
                        self.tell_words(trip);
                        trip.first |= !trip.trusted;
                        trip.trusted = true;
                        trip.accepted = true;
                        pond.remember(self.to, false);
                    }
                    *turn = None;
                    return self.pour(pond, trip, since, line, call.ear, point);
                }
                kind::END => return ended(body, trip.whole),
                _ => return Next::broke("something out of turn"),
            }
        }
    }

    /// Tells the window the words, if there are any that it doesn't have.
    fn tell_words(&self, trip: &mut Trip) {
        if let Some(words) = trip.words
            && trip.told.replace(words) != Some(words)
        {
            self.story.tell(Event::Words {
                transfer: self.id,
                words: words::spelled(words),
            });
        }
    }

    /// Sends the files, and listens for how much of them has arrived.
    fn pour(
        &self,
        pond: &Pond,
        trip: &mut Trip,
        since: &mut Instant,
        line: &Line,
        ear: &mut Ear,
        point: Point,
    ) -> Next {
        let flow = Flow::default();
        let total = trip.load.manifest.total;
        self.story.goes_on_from(before(&trip.load, point));
        // The pulse still beats as slowly as while the receiver was asked.
        line.nudge();
        let was_whole = trip.whole;
        let (load, trail) = (&trip.load, &mut trip.trail);
        let next = thread::scope(|scope| {
            outflow::start(scope, load, trail, point, line, &flow);
            let next = loop {
                let (kind, body) = match ear.hear(Instant::now() + pond.tuning.silence) {
                    Ok(heard) => heard,
                    Err(gone) => break gone.into(),
                };
                *since = Instant::now();
                match kind {
                    kind::STILL => {}
                    kind::GOT => {
                        let Some(arrived) = body.try_into().ok().map(u64::from_be_bytes) else {
                            break Next::broke("a number that isn't");
                        };
                        if arrived > total {
                            break Next::broke("more than there is");
                        }
                        self.story.moving(arrived);
                    }
                    kind::END => {
                        break ended(body, was_whole || flow.is_whole.load(Ordering::Acquire));
                    }
                    _ => break Next::broke("something out of turn"),
                }
            };
            // While our own last word is on its way, the line stays open for it.
            if !line.is_parting() {
                line.cut();
            }
            next
        });
        trip.whole |= flow.is_whole.load(Ordering::Acquire);
        match lock(&flow.failure).take() {
            Some(failure) => Next::failed(failure),
            None => next,
        }
    }

    /// The receiver still waits for more of a cancelled transfer. If it can be reached soon, it is
    /// told not to.
    fn withdraw(&self, pond: &Arc<Pond>) {
        let give_up = Instant::now() + WITHDRAW;
        while Instant::now() < give_up && !pond.is_leaving() {
            if let Ok((channel, _)) = pond.greet(self.to, Instant::now() + REACH)
                && channel.voice.say(kind::WITHDRAW, &self.id.0).is_ok()
            {
                return;
            }
            thread::sleep(Duration::from_millis(500));
        }
    }
}

fn ended(body: &[u8], is_whole: bool) -> Next {
    match Ending::read(body) {
        None => Next::broke("an end that makes no sense"),
        Some(Ending::Busy) => Next::Busy,
        Some(Ending::Arrived) if !is_whole => Next::broke("thanks for what it can't have"),
        Some(ending) => Next::Over(ending.heard()),
    }
}

fn is_in(point: &Point, load: &Load) -> bool {
    match load.manifest.file(point.file) {
        Some(entry) => point.held <= entry.size,
        None => point.held == 0 && point.file as usize == load.manifest.files.len(),
    }
}

/// How many bytes come before `point`.
fn before(load: &Load, point: Point) -> u64 {
    let manifest = &load.manifest;
    let files = &manifest.files[..point.file as usize];
    let whole: u64 = files
        .iter()
        .map(|entry| manifest.entries[*entry as usize].size)
        .sum();
    whole + point.held
}

/// The right to ask a device that we meet for the first time. Given back when dropped.
pub struct Turn {
    pub pond: Arc<Pond>,
    pub to: PeerId,
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.pond.give_turn_back(self.to);
    }
}

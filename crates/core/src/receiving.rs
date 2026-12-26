//! Our side of a transfer that somebody else started.
//!
//! It outlives the connections that it comes over: a new one that brings the same offer from the
//! same device takes the place of the old one, and is told how things stand.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, ScopedJoinHandle};
use std::time::{Duration, Instant};

use crate::api::{Answer, Event, Failure, Outcome, PeerId, TransferId};
use crate::batch::{Batch, Part, Pool, queue};
use crate::channel::{Channel, Ear, Gone, Line, Voice};
use crate::engine::{Admission, Pond};
use crate::home::{hex, staging_name};
use crate::landing::{Check, Disk, Fault, Landing};
use crate::lock;
use crate::manifest::{Incoming, Manifest, Offer};
use crate::story::Story;
use crate::strangers::Place;
use crate::wire::{Ending, Hello, kind};
use crate::words::{self, Pair};

/// How often the sender hears how much was written.
const ACKNOWLEDGE: Duration = Duration::from_millis(50);
/// The longest time that an offer may take to come in.
const OFFER: Duration = Duration::from_secs(60);
/// For how long a transfer that is over is remembered, for a sender that missed the end of it.
const REMEMBER: Duration = Duration::from_secs(300);
/// A sender that is still there is back within this time after a break, or soon after.
const BACK: Duration = Duration::from_secs(1);
/// How often a sender that isn't back is asked whether it will be.
const ASK: Duration = Duration::from_secs(3);

pub struct Receiving {
    pub id: TransferId,
    from: PeerId,
    digest: blake3::Hash,
    /// Dropped at the end, for it can be large.
    manifest: Mutex<Arc<Manifest>>,
    accepted: bool,
    /// What the window shows, on first contact.
    words: Option<Pair>,
    story: Story,
    stand: Mutex<Stand>,
    changed: Condvar,
    total: u64,
    /// The disk on which it has room for all of it.
    disk: OnceLock<u64>,
    /// Held by the connection that brings the files.
    landing: Mutex<Option<Landing>>,
    written: AtomicU64,
}

struct Stand {
    phase: Phase,
    line: Option<Arc<Line>>,
    /// When the last connection was lost, or it was over.
    since: Instant,
    /// A stranger's place among those that may ask.
    place: Option<Place>,
    /// The sender may know that the answer was yes.
    told_yes: bool,
    /// When the sender was last asked whether there is more to come.
    asked: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Asking,
    /// The answer was yes, and room is being made.
    Preparing,
    Moving,
    /// Everything is here and gets its real name. It is too late to cancel.
    Placing,
    Over(Ending),
}

/// Why the reading of files stopped.
enum Stop {
    Lost,
    Broke(&'static str),
    Ended(Ending),
    /// We said our own last word.
    Parting,
    Sent,
    /// The threads behind stopped. They know why.
    Behind,
}

impl From<Gone> for Stop {
    fn from(gone: Gone) -> Self {
        match gone {
            Gone::Broke(what) => Self::Broke(what),
            Gone::Lost | Gone::Version => Self::Lost,
        }
    }
}

/// Takes a call from its commitment to a nonce to its end.
///
/// Our own nonce lets the caller work out the two words. So it gets it only once its offer is here
/// and has a place among the questions, which it then can't try again and again.
pub fn receive(
    pond: &Arc<Pond>,
    channel: Channel,
    commitment: [u8; 32],
    hello: &Hello,
    from: SocketAddr,
) {
    let Channel {
        mut ear,
        voice,
        them,
        handshake,
    } = channel;
    // Strangers can take up only so much at a time.
    let mut place = None;
    if !pond.knows(them) {
        place = pond.strangers.may_offer();
        if place.is_none() {
            return;
        }
    }
    let about: Arc<OnceLock<Arc<Receiving>>> = Arc::default();
    let seen = about.clone();
    let mut told = u64::MAX;
    let line = Line::new(voice, pond.tuning.silence, move |voice| {
        seen.get()?.report(voice, &mut told)
    });
    let _here = pond.connected(them);
    let offer = match hear_offer(pond, &mut ear, place.as_mut()) {
        Ok(offer) => offer,
        Err(ending) => {
            line.close(&mut ear, ending);
            return;
        }
    };
    // The window learns who asks before it learns what.
    pond.show_guest(them, hello, from);
    let admission = pond.earlier(them, &offer).unwrap_or_else(|| {
        let exchange = || exchange_nonces(pond, &line.voice, &mut ear, &handshake, commitment);
        admit(pond, them, hello, offer, place, exchange)
    });
    match admission {
        Ok(receiving) => {
            let _ = about.set(receiving.clone());
            receiving.converse(pond, &line, &mut ear);
        }
        Err(ending) => {
            line.close(&mut ear, ending);
        }
    }
}

/// Lets a new transfer in, with the two words if either side doesn't know the other.
fn admit(
    pond: &Pond,
    them: PeerId,
    hello: &Hello,
    offer: Offer,
    mut place: Option<Place>,
    exchange_nonces: impl FnOnce() -> crate::channel::Result<Pair>,
) -> Admission {
    if pond.knows(them) && hello.knows_you {
        return pond.receiving(them, offer, None, None);
    }
    // Where nobody is asked, nobody compares words here. The sender may still want to.
    if !pond.always_accepts(them) {
        // It needs a place even if we know it: anybody that we once accepted could guess too.
        if place.is_none() {
            place = pond.strangers.may_offer();
        }
        if !place.as_mut().is_some_and(|place| place.ask(them)) {
            return Err(Some(Ending::Busy));
        }
    }
    let words = exchange_nonces().map_err(|_| None)?;
    pond.receiving(them, offer, Some(words), place)
}

fn exchange_nonces(
    pond: &Pond,
    voice: &Voice,
    ear: &mut Ear,
    handshake: &[u8],
    commitment: [u8; 32],
) -> crate::channel::Result<Pair> {
    let mut ours = [0; 32];
    getrandom::fill(&mut ours).map_err(|_| Gone::Lost)?;
    voice.say(kind::NONCE, &ours)?;
    let by = Instant::now() + pond.tuning.handshake;
    let theirs: [u8; 32] = loop {
        match ear.hear(by)? {
            (kind::STILL, _) => {}
            (kind::REVEAL, body) => {
                break body.try_into().map_err(|_| Gone::Broke("half a nonce"))?;
            }
            _ => return Err(Gone::Broke("no nonce")),
        }
    };
    if blake3::hash(&theirs) != blake3::Hash::from_bytes(commitment) {
        return Err(Gone::Broke("another nonce than it committed to"));
    }
    Ok(words::pair(handshake, &theirs, &ours))
}

/// The whole offer. Otherwise what to answer, if anything.
fn hear_offer(
    pond: &Pond,
    ear: &mut Ear,
    mut place: Option<&mut Place>,
) -> Result<Offer, Option<Ending>> {
    let end = Instant::now() + OFFER;
    let mut incoming = Incoming::default();
    loop {
        match ear.hear(end.min(Instant::now() + pond.tuning.silence)) {
            Ok((kind::STILL, _)) => {}
            Ok((kind::OFFER, part)) => {
                if !place.as_mut().is_none_or(|place| place.grow(part.len())) {
                    return Err(Some(Ending::Busy));
                }
                incoming.more(part).map_err(|_| None)?;
            }
            Ok((kind::OFFERED, _)) => return incoming.finish().map_err(|_| None),
            _ => return Err(None),
        }
    }
}

impl Receiving {
    /// A new one. The window is told, unless it is accepted already.
    pub fn new(
        pond: &Pond,
        from: PeerId,
        offer: Offer,
        words: Option<Pair>,
        place: Option<Place>,
        accepted: bool,
    ) -> Self {
        Self {
            id: offer.transfer,
            from,
            digest: offer.digest,
            story: Story::new(offer.transfer, offer.manifest.total, pond.events.clone()),
            total: offer.manifest.total,
            disk: OnceLock::new(),
            manifest: Mutex::new(Arc::new(offer.manifest)),
            accepted,
            words,
            stand: Mutex::new(Stand {
                phase: Phase::Asking,
                line: None,
                since: Instant::now(),
                place,
                told_yes: false,
                asked: None,
            }),
            changed: Condvar::new(),
            landing: Mutex::default(),
            written: AtomicU64::new(0),
        }
    }

    pub fn announce(&self) {
        self.story.tell(Event::Offered {
            transfer: self.id,
            from: self.from,
            contents: lock(&self.manifest).contents(),
            words: self.words.map(words::spelled),
            accepted: self.accepted,
        });
    }

    pub fn is_same(&self, from: PeerId, digest: blake3::Hash) -> bool {
        self.from == from && self.digest == digest
    }

    pub fn from(&self) -> PeerId {
        self.from
    }

    pub fn is_asking(&self) -> bool {
        lock(&self.stand).phase == Phase::Asking
    }

    fn is_over(&self) -> bool {
        matches!(lock(&self.stand).phase, Phase::Over(_))
    }

    pub fn is_placing(&self) -> bool {
        lock(&self.stand).phase == Phase::Placing
    }

    /// Over, and nobody has to hear of it any more.
    pub fn is_quiet(&self) -> bool {
        self.over_since().is_some()
    }

    /// Since when it is quiet.
    pub fn over_since(&self) -> Option<Instant> {
        let stand = lock(&self.stand);
        (matches!(stand.phase, Phase::Over(_)) && stand.line.is_none()).then_some(stand.since)
    }

    /// The window's answer, or that of "always". Making room can take a moment, so this returns
    /// before it is done.
    pub fn answer(self: &Arc<Self>, pond: &Arc<Pond>, answer: Answer) {
        {
            let mut stand = lock(&self.stand);
            if stand.phase != Phase::Asking {
                return;
            }
            if let Some(place) = stand.place.take() {
                place.answered();
            }
            if answer != Answer::Decline {
                stand.phase = Phase::Preparing;
            }
        }
        if answer == Answer::Decline {
            self.finish(pond, Ending::Declined, Outcome::Declined);
            return;
        }
        pond.remember(self.from, answer == Answer::AcceptAlways);
        let (receiving, pond) = (self.clone(), pond.clone());
        thread::spawn(move || receiving.prepare(&pond));
    }

    fn prepare(&self, pond: &Pond) {
        let folder = lock(&pond.state).me.folder.clone();
        let staging = folder.join(staging_name(&hex(&self.id.0)));
        pond.note_unfinished(self.id, &staging);
        let manifest = lock(&self.manifest).clone();
        let landing = pond
            .reserve(self, &folder, self.total)
            .and_then(|()| Landing::begin(&folder, &staging, manifest));
        match landing {
            Ok(landing) => {
                *lock(&self.landing) = Some(landing);
                let mut stand = lock(&self.stand);
                if stand.phase == Phase::Preparing {
                    stand.phase = Phase::Moving;
                    self.story.moving(0);
                    match stand.line.clone() {
                        Some(line) => self.say_accept(&mut stand, &line),
                        None => self.story.stalled(),
                    }
                    return;
                }
                drop(stand);
                self.clear(pond);
            }
            Err(failure) => {
                pond.finished(self.id);
                self.finish(pond, Ending::of(&failure), Outcome::Failed(failure));
            }
        }
    }

    /// Tells the sender where to carry on. Called when nothing is being received.
    fn say_accept(&self, stand: &mut Stand, line: &Line) {
        stand.told_yes = true;
        let point = lock(&self.landing)
            .as_ref()
            .map(|landing| landing.check.point);
        if let Some(point) = point {
            let _ = line.voice.say(kind::ACCEPT, &point.bytes());
            line.nudge();
        }
    }

    /// The sender cancelled it while there was no connection.
    pub fn withdrawn(&self, pond: &Pond, by: PeerId) {
        if by == self.from {
            self.finish(pond, Ending::Cancelled, Outcome::Cancelled { by_us: false });
        }
    }

    pub fn cancel(&self, pond: &Pond) {
        if let Some(place) = lock(&self.stand).place.take() {
            place.answered();
        }
        self.finish(pond, Ending::Cancelled, Outcome::Cancelled { by_us: true });
    }

    /// The sender says, on another connection, that no more of it will come.
    pub fn given_up(&self, pond: &Pond, ending: &Ending) {
        if lock(&self.stand).line.is_some() {
            return;
        }
        match ending {
            Ending::Cancelled => self.withdrawn(pond, self.from),
            _ => self.finish(pond, Ending::Lost, Outcome::Failed(Failure::Lost)),
        }
    }

    /// Whether to ask the sender if there is more to come. Not true again before a while.
    pub fn is_abandoned(&self) -> bool {
        let mut stand = lock(&self.stand);
        let is_due = stand.line.is_none()
            && !matches!(stand.phase, Phase::Placing | Phase::Over(_))
            && stand.since.elapsed() >= BACK
            && stand.asked.is_none_or(|asked| asked.elapsed() >= ASK);
        if is_due {
            stand.asked = Some(Instant::now());
        }
        is_due
    }

    /// It has room for all of it on this disk.
    pub fn reserved(&self, disk: u64) {
        let _ = self.disk.set(disk);
    }

    /// How many bytes it will still write to this disk.
    pub fn promised(&self, disk: u64) -> u64 {
        if self.disk.get() != Some(&disk) || self.is_over() {
            return 0;
        }
        self.total
            .saturating_sub(self.written.load(Ordering::Acquire))
    }

    /// Ends it, unless it is over or as good as over. The first reason counts.
    fn finish(&self, pond: &Pond, ending: Ending, outcome: Outcome) {
        let has_line = {
            let mut stand = lock(&self.stand);
            if matches!(stand.phase, Phase::Placing | Phase::Over(_)) {
                return;
            }
            stand.phase = Phase::Over(ending.clone());
            stand.since = Instant::now();
            stand.place = None;
            *lock(&self.manifest) = Arc::default();
            self.story.end(outcome);
            if let Some(line) = &stand.line {
                line.part(ending);
            }
            stand.line.is_some()
        };
        // Otherwise the connection does this when it has let go of the files.
        if !has_line {
            self.clear(pond);
        }
    }

    fn clear(&self, pond: &Pond) {
        let landing = lock(&self.landing).take();
        if let Some(landing) = landing {
            landing.disk.clear();
            pond.finished(self.id);
        }
    }

    /// Ends what has waited too long for its sender. True when it can be forgotten.
    pub fn expire(&self, pond: &Pond) -> bool {
        {
            let stand = lock(&self.stand);
            // The sender gives up first, and we a little later.
            let patience = match stand.phase {
                Phase::Over(_) => REMEMBER,
                _ if !stand.told_yes => pond.tuning.unasked * 5 / 4,
                _ => pond.tuning.lost * 5 / 4,
            };
            if stand.line.is_some() || stand.since.elapsed() < patience {
                return false;
            }
            if matches!(stand.phase, Phase::Over(_)) {
                return true;
            }
        }
        self.finish(pond, Ending::Lost, Outcome::Failed(Failure::Lost));
        false
    }

    /// Tells both sides how far it is, at each beat, and wants many beats while files come in.
    fn report(&self, voice: &Voice, told: &mut u64) -> Option<Duration> {
        let written = self.written.load(Ordering::Acquire);
        if *told != written && self.is_moving() {
            *told = written;
            let _ = voice.say(kind::GOT, &written.to_be_bytes());
            self.story.moving(written);
        }
        self.is_moving().then(|| {
            self.story.look();
            ACKNOWLEDGE
        })
    }

    fn is_moving(&self) -> bool {
        lock(&self.stand).phase == Phase::Moving
    }

    /// One connection, from its offer to its end.
    fn converse(self: &Arc<Self>, pond: &Arc<Pond>, line: &Arc<Line>, ear: &mut Ear) {
        if !self.attach(line) {
            line.close(ear, None);
            return;
        }
        if self.accepted {
            self.answer(pond, Answer::Accept);
        }
        let ending = match self.listen(pond, line, ear) {
            Stop::Lost => None,
            Stop::Broke(what) => {
                let failure = Failure::Other(format!("The other device sent {what}"));
                line.cut();
                self.finish(pond, Ending::Lost, Outcome::Failed(failure));
                None
            }
            Stop::Ended(ending) => {
                self.finish(pond, ending.clone(), ending.clone().heard());
                // Said back, so that the sender knows that it was heard.
                Some(ending)
            }
            Stop::Parting | Stop::Sent | Stop::Behind => None,
        };
        // Before the last words, for which a slow connection can take a while.
        if self.is_over() {
            self.clear(pond);
        }
        line.close(ear, ending);
        {
            let mut stand = lock(&self.stand);
            if stand
                .line
                .as_ref()
                .is_some_and(|here| Arc::ptr_eq(here, line))
            {
                stand.line = None;
                stand.since = Instant::now();
            }
            if stand.phase == Phase::Moving {
                self.story.stalled();
            }
        }
        self.changed.notify_all();
        // Cancelled in between.
        if self.is_over() {
            self.clear(pond);
        }
    }

    /// Takes the place of an older connection, and tells the new one how things stand.
    fn attach(&self, line: &Arc<Line>) -> bool {
        let mut stand = lock(&self.stand);
        let give_up = Instant::now() + Duration::from_secs(10);
        // The sender noticed before us that the old one is dead.
        while let Some(old) = &stand.line {
            old.cut();
            if Instant::now() > give_up {
                return false;
            }
            stand = self
                .changed
                .wait_timeout(stand, Duration::from_millis(100))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        stand.line = Some(line.clone());
        match &stand.phase {
            Phase::Asking => {
                let words = self.words.as_ref().map_or(&[][..], |pair| &pair[..]);
                let _ = line.voice.say(kind::ASKING, words);
            }
            Phase::Moving => {
                self.story.moving(self.written.load(Ordering::Acquire));
                self.say_accept(&mut stand, line);
            }
            // The one that is at work says how it went.
            Phase::Preparing | Phase::Placing => {}
            Phase::Over(ending) => line.part(ending.clone()),
        }
        true
    }

    fn listen(self: &Arc<Self>, pond: &Arc<Pond>, line: &Arc<Line>, ear: &mut Ear) -> Stop {
        loop {
            let (kind, body) = match ear.hear(Instant::now() + pond.tuning.silence) {
                Ok(heard) => heard,
                Err(_) if line.is_parting() => return Stop::Parting,
                Err(gone) => return gone.into(),
            };
            if line.is_parting() {
                return Stop::Parting;
            }
            match kind {
                kind::STILL => {}
                kind::END => return ended(body),
                kind::DATA | kind::HASH | kind::SENT if self.is_moving() => {
                    let body = body.to_vec();
                    return match self.take_in(pond, line, ear, kind, &body) {
                        Stop::Sent => {
                            self.place(pond, line);
                            Stop::Sent
                        }
                        stop => stop,
                    };
                }
                // Cancelled a moment ago: what still comes was sent before that was heard.
                _ if line.is_parting() => return Stop::Parting,
                _ => return Stop::Broke("something out of turn"),
            }
        }
    }

    /// Everything is here and checked. Gives it its place.
    fn place(&self, pond: &Pond, line: &Line) {
        {
            let mut stand = lock(&self.stand);
            if stand.phase != Phase::Moving {
                return;
            }
            stand.phase = Phase::Placing;
        }
        let placed = lock(&self.landing)
            .take()
            .map_or(Err(Failure::CantWrite), |mut landing| {
                let placed = landing.disk.place();
                if placed.is_err() {
                    landing.disk.clear();
                }
                placed
            });
        pond.finished(self.id);
        let (ending, outcome) = match placed {
            Ok(paths) => (Ending::Arrived, Outcome::Arrived { paths }),
            Err(failure) => (Ending::of(&failure), Outcome::Failed(failure)),
        };
        let mut stand = lock(&self.stand);
        stand.phase = Phase::Over(ending.clone());
        stand.since = Instant::now();
        *lock(&self.manifest) = Arc::default();
        line.part(ending);
        self.story.end(outcome);
    }

    /// Takes files off the network. Two threads check and write them meanwhile, so that none waits
    /// for the others.
    fn take_in(&self, pond: &Pond, line: &Line, ear: &mut Ear, kind: u8, body: &[u8]) -> Stop {
        let mut landing = lock(&self.landing);
        let Some(landing) = landing.as_mut() else {
            return Stop::Broke("files after the end");
        };
        ear.widen();
        let fault = Mutex::new(None);
        // Told from the thread that found it, for this one may be waiting for the next message.
        let found = |what: Fault| {
            match &what {
                Fault::Broke(_) => line.cut(),
                Fault::Failed(failure) => {
                    let outcome = Outcome::Failed(failure.clone());
                    self.finish(pond, Ending::of(failure), outcome);
                }
            }
            lock(&fault).get_or_insert(what);
        };
        let written = &self.written;
        let stop = thread::scope(|scope| {
            let mut behind = Behind::start(scope, landing, &found, written);
            let first = behind.batch();
            if let Some(batch) = first {
                batch.bytes[..body.len()].copy_from_slice(body);
            }
            let mut heard = Ok((kind, body.len()));
            let stop = loop {
                let (kind, length) = match heard {
                    Ok(heard) => heard,
                    Err(gone) => break Stop::from(gone),
                };
                if line.is_parting() {
                    break Stop::Parting;
                }
                let Some(batch) = behind.batch() else {
                    break Stop::Behind;
                };
                let at = batch.used;
                match kind {
                    kind::STILL => {}
                    kind::DATA => batch.took(length),
                    kind::HASH => match batch.bytes[at..at + length].try_into() {
                        Ok(hash) => batch.parts.push(Part::End(hash)),
                        Err(_) => break Stop::Broke("half a hash"),
                    },
                    kind::SENT => break Stop::Sent,
                    kind::END => break ended(&batch.bytes[at..at + length]),
                    _ => break Stop::Broke("something out of turn"),
                }
                // On a slow network each message is passed on as it comes, and on a fast one as
                // many together as there are.
                if (batch.is_full() || !ear.has_more()) && !behind.pass_on() {
                    break Stop::Behind;
                }
                let Some(batch) = behind.batch() else {
                    break Stop::Behind;
                };
                let by = Instant::now() + pond.tuning.silence;
                heard = ear.hear_into(&mut batch.bytes[batch.used..], by);
            };
            behind.finish();
            stop
        });
        let fault = lock(&fault).take();
        match (stop, fault) {
            (_, Some(Fault::Broke(what))) => Stop::Broke(what),
            (_, Some(Fault::Failed(_))) => Stop::Behind,
            (Stop::Sent, None) if !landing.is_whole() => Stop::Broke("an end before the end"),
            (stop, None) => stop,
        }
    }
}

/// What a sender may say as its last word.
fn ended(body: &[u8]) -> Stop {
    match Ending::read(body) {
        Some(
            ending @ (Ending::Cancelled
            | Ending::CantRead { .. }
            | Ending::Changed { .. }
            | Ending::Lost),
        ) => Stop::Ended(ending),
        _ => Stop::Broke("an end that makes no sense"),
    }
}

/// The threads that check and write.
struct Behind<'scope> {
    pool: Pool,
    batch: Option<Batch>,
    to_check: Option<SyncSender<Batch>>,
    threads: Vec<ScopedJoinHandle<'scope, ()>>,
}

impl<'scope> Behind<'scope> {
    fn start<'env>(
        scope: &'scope thread::Scope<'scope, 'env>,
        landing: &'env mut Landing,
        found: &'env (dyn Fn(Fault) + Sync),
        written: &'env AtomicU64,
    ) -> Self {
        let (pool, give_back) = Pool::new();
        let (to_check, received) = queue();
        let (to_write, checked) = queue();
        let Landing { check, disk } = landing;
        let threads = vec![
            scope.spawn(move || check_all(check, &received, &to_write, found)),
            scope.spawn(move || write_all(disk, &checked, &give_back, found, written)),
        ];
        Self {
            pool,
            batch: None,
            to_check: Some(to_check),
            threads,
        }
    }

    /// The batch to fill. `None` when a thread behind has stopped.
    fn batch(&mut self) -> Option<&mut Batch> {
        if self.batch.is_none() {
            self.batch = self.pool.take();
        }
        self.batch.as_mut()
    }

    fn pass_on(&mut self) -> bool {
        match self.batch.take_if(|batch| !batch.is_empty()) {
            Some(batch) => self
                .to_check
                .as_ref()
                .is_some_and(|to_check| to_check.send(batch).is_ok()),
            None => true,
        }
    }

    /// Lets everything that came in be written, so that it needn't be sent again.
    fn finish(&mut self) {
        self.pass_on();
        self.to_check = None;
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn check_all(
    check: &mut Check,
    received: &Receiver<Batch>,
    to_write: &SyncSender<Batch>,
    found: &(dyn Fn(Fault) + Sync),
) {
    while let Ok(batch) = received.recv() {
        if let Err(fault) = check.batch(&batch) {
            found(fault);
            return;
        }
        if to_write.send(batch).is_err() {
            return;
        }
    }
}

fn write_all(
    disk: &mut Disk,
    checked: &Receiver<Batch>,
    give_back: &SyncSender<Batch>,
    found: &(dyn Fn(Fault) + Sync),
    written: &AtomicU64,
) {
    while let Ok(batch) = checked.recv() {
        // Whatever else has come by now is written along with it, which helps with small files.
        let batches: Vec<_> = std::iter::once(batch).chain(checked.try_iter()).collect();
        let wrote = |bytes| {
            written.fetch_add(bytes, Ordering::Release);
        };
        if let Err(failure) = disk.batches(&batches, wrote) {
            found(Fault::Failed(failure));
            return;
        }
        for batch in batches {
            let _ = give_back.send(batch);
        }
    }
}

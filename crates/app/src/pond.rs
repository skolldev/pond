//! What the window knows of the pond: who is here, and what is on its way.
//!
//! It changes only through [`Pond::hear`], one [`Event`] at a time, and through what the user does.
//! It holds up under any order of events: what comes for a transfer that is over or was never heard
//! of changes nothing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use pond_core::api::{
    Answer, Contents, Direction, Event, Me, Outcome, Peer, PeerId, TransferId, Trouble,
};

use crate::clock::Moment;
use crate::words;

/// How long a pad says that a file has arrived.
const FRESH: Duration = Duration::from_secs(6);

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// The receiver hasn't answered yet.
    Asking,
    /// They said yes, and nothing has come yet.
    Agreed,
    Moving,
    Over(Outcome),
}

/// One sending of one or more files, in either direction.
#[derive(Clone, Debug)]
pub struct Transfer {
    pub id: TransferId,
    pub with: PeerId,
    pub direction: Direction,
    pub contents: Contents,
    /// What the user picked, to send it again. Empty when receiving.
    pub paths: Vec<PathBuf>,
    pub words: Option<String>,
    pub stage: Stage,
    pub arrived: u64,
    pub total: u64,
    pub left: Option<Duration>,
    pub stalled: bool,
}

impl Transfer {
    /// How much has arrived, from 0 to 1.
    pub fn part(&self) -> f32 {
        match self.stage {
            Stage::Over(Outcome::Arrived { .. }) => 1.,
            // Many empty files are nothing to measure, and still on their way.
            _ if self.total == 0 => 0.,
            _ => (self.arrived as f64 / self.total as f64) as f32,
        }
    }

    pub fn is_over(&self) -> bool {
        matches!(self.stage, Stage::Over(_))
    }

    pub fn sending(&self) -> bool {
        self.direction == Direction::Sending
    }
}

/// Files that came, at rest on the shore.
#[derive(Clone, Debug, PartialEq)]
pub struct Received {
    pub id: TransferId,
    pub from: String,
    pub contents: Contents,
    pub paths: Vec<PathBuf>,
}

/// What an event meant, for whoever shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum Happening {
    Came(PeerId),
    Left(PeerId),
    /// Somebody wants to give us something, and waits for an answer.
    Asked(TransferId),
    /// Something is on its way to us that needs no answer.
    Coming(TransferId),
    /// A transfer that this window didn't know is being sent.
    Going(TransferId),
    Over(TransferId),
    NotFound(String),
    /// What is wrong has changed.
    Trouble,
}

#[derive(Default)]
pub struct Pond {
    pub me: Option<Me>,
    pub trouble: Option<Trouble>,
    peers: Vec<Peer>,
    /// Those that can't be reached now, and stay only while something with them is unfinished.
    away: Vec<PeerId>,
    transfers: Vec<Transfer>,
    received: Vec<Received>,
    fresh: HashMap<PeerId, (String, Moment)>,
}

impl Pond {
    /// Everyone who has a pad, in the order they came.
    pub fn peers(&self) -> &[Peer] {
        &self.peers
    }

    pub fn peer(&self, id: PeerId) -> Option<&Peer> {
        self.peers.iter().find(|peer| peer.id == id)
    }

    /// Whether something can be sent to it now.
    pub fn reachable(&self, id: PeerId) -> bool {
        self.peer(id).is_some() && !self.away.contains(&id)
    }

    /// The name of somebody, also when they were never announced.
    pub fn name(&self, id: PeerId) -> &str {
        self.peer(id)
            .map_or("Somebody nearby", |peer| peer.name.as_str())
    }

    pub fn transfers(&self) -> &[Transfer] {
        &self.transfers
    }

    pub fn transfer(&self, id: TransferId) -> Option<&Transfer> {
        self.transfers.iter().find(|transfer| transfer.id == id)
    }

    /// Newest last.
    pub fn received(&self) -> &[Received] {
        &self.received
    }

    /// How many transfers quitting would break off.
    pub fn under_way(&self) -> usize {
        let waits_for_us = |t: &&Transfer| t.stage == Stage::Asking && !t.sending();
        let busy = self.transfers.iter().filter(|t| !t.is_over());
        busy.clone().count() - busy.filter(waits_for_us).count()
    }

    /// Whether files are on their way, rather than waiting for a yes.
    pub fn is_busy(&self) -> bool {
        let is_on = |t: &Transfer| matches!(t.stage, Stage::Agreed | Stage::Moving);
        self.transfers.iter().any(is_on)
    }

    /// The offer to ask about now: the one that has waited longest.
    pub fn question(&self) -> Option<&Transfer> {
        self.questions().next()
    }

    pub fn questions(&self) -> impl Iterator<Item = &Transfer> {
        self.transfers
            .iter()
            .filter(|t| t.stage == Stage::Asking && !t.sending())
    }

    /// Our own sending that shows its two words now.
    pub fn first_meeting(&self) -> Option<&Transfer> {
        self.transfers
            .iter()
            .find(|t| t.sending() && t.stage == Stage::Asking && t.words.is_some())
    }

    /// The user gives `paths` to somebody. The engine tells what they hold once it has looked.
    pub fn send(&mut self, id: TransferId, with: PeerId, paths: Vec<PathBuf>) {
        let names = paths
            .iter()
            .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()));
        let contents = Contents {
            names: names.take(8).collect(),
            items: paths.len(),
            ..Default::default()
        };
        self.begin(id, with, Direction::Sending, contents, paths);
    }

    fn begin(
        &mut self,
        id: TransferId,
        with: PeerId,
        direction: Direction,
        contents: Contents,
        paths: Vec<PathBuf>,
    ) {
        self.fresh.remove(&with);
        self.transfers.push(Transfer {
            id,
            with,
            direction,
            total: contents.bytes,
            contents,
            paths,
            words: None,
            stage: Stage::Asking,
            arrived: 0,
            left: None,
            stalled: false,
        });
    }

    /// The user answered an offer.
    pub fn answer(&mut self, id: TransferId, answer: Answer) {
        let Some(transfer) = self.transfers.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if transfer.stage != Stage::Asking {
            return;
        }
        // Shown at once. What the engine ends it with changes nothing any more.
        transfer.stage = match answer {
            Answer::Accept | Answer::AcceptAlways => Stage::Agreed,
            Answer::Decline => Stage::Over(Outcome::Declined),
        };
    }

    /// The sheet of a transfer has come to its rest, wherever that is.
    pub fn settle(&mut self, id: TransferId, now: Moment) {
        let Some(at) = self.transfers.iter().position(|t| t.id == id) else {
            return;
        };
        let transfer = self.transfers.remove(at);
        let name = self.name(transfer.with).to_owned();
        if let Stage::Over(Outcome::Arrived { paths }) = transfer.stage {
            if transfer.direction == Direction::Sending {
                let done = format!("{} has it", words::person(&name));
                self.fresh.insert(transfer.with, (done, now));
            } else {
                self.received.push(Received {
                    id,
                    from: name,
                    contents: transfer.contents,
                    paths,
                });
            }
        }
        self.let_go(transfer.with);
    }

    /// Takes the oldest received files off the shore until `most` are left. The files stay where
    /// they were saved.
    pub fn keep_received(&mut self, most: usize) {
        let extra = self.received.len().saturating_sub(most);
        self.received.drain(..extra);
    }

    /// What a pad says under its name, in at most two short lines, or `brief` ones where there is
    /// little room.
    pub fn status(&self, id: PeerId, now: Moment, brief: bool) -> Option<(String, String)> {
        let plain = |text: &str| Some((text.to_owned(), String::new()));
        let with: Vec<&Transfer> = self.transfers.iter().filter(|t| t.with == id).collect();
        // Whoever waits for us comes first, for that is where something is to be done.
        if with
            .iter()
            .any(|t| t.stage == Stage::Asking && !t.sending())
        {
            return plain(if brief { "Is asking" } else { "Is asking you" });
        }
        let on_its_way = |t: &&&Transfer| {
            // One that arrived counts until its sheet is there too: small files are faster than it.
            let has_arrived = matches!(t.stage, Stage::Over(Outcome::Arrived { .. }));
            matches!(t.stage, Stage::Agreed | Stage::Moving) || has_arrived
        };
        let moving: Vec<&Transfer> = with.iter().filter(on_its_way).copied().collect();
        match moving.as_slice() {
            [] if with.iter().any(|t| t.stage == Stage::Asking) => plain(if brief {
                "Waiting"
            } else {
                "Waiting for a yes"
            }),
            [] => {
                let failed = with.iter().rev().find_map(|t| match &t.stage {
                    Stage::Over(outcome) => words::ended_briefly(outcome, t.direction),
                    _ => None,
                });
                if let Some(why) = failed {
                    return plain(why);
                }
                let (text, since) = self.fresh.get(&id)?;
                (now.saturating_sub(*since) < FRESH).then(|| (text.clone(), String::new()))
            }
            [one] => match one.stage {
                Stage::Agreed => plain("On its way"),
                // Empty files are nothing to count.
                _ if one.total == 0 => plain("On its way"),
                _ if one.stalled => Some(("Connection lost".into(), "Looking again".into())),
                _ => Some((
                    words::progress(one.arrived, one.total),
                    one.left
                        .map(|left| words::left(left, brief))
                        .unwrap_or_default(),
                )),
            },
            several => {
                let left = several.iter().filter_map(|t| t.left).max();
                Some((
                    format!("{} on their way", several.len()),
                    left.map(|left| words::left(left, brief))
                        .unwrap_or_default(),
                ))
            }
        }
    }

    /// When a pad next has something else to say by itself.
    pub fn next_change(&self, now: Moment) -> Option<Moment> {
        self.fresh
            .values()
            .map(|(_, since)| *since + FRESH)
            .filter(|at| *at > now)
            .min()
    }

    /// Takes in one event from the engine.
    pub fn hear(&mut self, event: Event) -> Option<Happening> {
        match event {
            Event::Me(me) => {
                self.me = Some(me);
                None
            }
            Event::Peer(peer) => {
                self.away.retain(|id| *id != peer.id);
                if let Some(known) = self.peers.iter_mut().find(|known| known.id == peer.id) {
                    *known = peer;
                    return None;
                }
                let id = peer.id;
                self.peers.push(peer);
                Some(Happening::Came(id))
            }
            Event::Gone(id) => {
                self.peer(id)?;
                if !self.away.contains(&id) {
                    self.away.push(id);
                }
                self.let_go(id).then_some(Happening::Left(id))
            }
            Event::Sending {
                transfer,
                to,
                contents,
            } => {
                if let Some(known) = self.transfer_mut(transfer) {
                    known.total = known.total.max(contents.bytes);
                    known.contents = contents;
                    if matches!(known.stage, Stage::Agreed | Stage::Moving) {
                        // Their Pond was restarted. They have nothing any more, and are asked again.
                        known.stage = Stage::Asking;
                        known.words = None;
                        known.arrived = 0;
                        known.left = None;
                        known.stalled = false;
                    }
                    return None;
                }
                if self.was_received(transfer) {
                    return None;
                }
                self.begin(transfer, to, Direction::Sending, contents, Vec::new());
                Some(Happening::Going(transfer))
            }
            Event::Offered {
                transfer,
                from,
                contents,
                words,
                accepted,
            } => {
                if self.transfer(transfer).is_some() || self.was_received(transfer) {
                    return None;
                }
                self.begin(transfer, from, Direction::Receiving, contents, Vec::new());
                let new = self.transfer_mut(transfer)?;
                new.words = words;
                if accepted {
                    new.stage = Stage::Agreed;
                    return Some(Happening::Coming(transfer));
                }
                Some(Happening::Asked(transfer))
            }
            Event::Words { transfer, words } => {
                let known = self.transfer_mut(transfer)?;
                known.words = Some(words);
                None
            }
            Event::Moving {
                transfer,
                arrived,
                total,
                speed: _,
                left,
                stalled,
            } => {
                let known = self.transfer_mut(transfer)?;
                if known.is_over() {
                    return None;
                }
                known.stage = Stage::Moving;
                known.total = total;
                known.arrived = arrived.min(total);
                known.left = left.filter(|_| !stalled);
                known.stalled = stalled;
                None
            }
            Event::Ended { transfer, outcome } => {
                let known = self.transfer_mut(transfer)?;
                if known.is_over() {
                    return None;
                }
                known.stalled = false;
                known.stage = Stage::Over(outcome);
                Some(Happening::Over(transfer))
            }
            Event::NotFound { address } => Some(Happening::NotFound(address)),
            Event::Trouble(trouble) => {
                let trouble = Some(trouble).filter(|trouble| *trouble != Trouble::Fine);
                let changed = self.trouble != trouble;
                self.trouble = trouble;
                changed.then_some(Happening::Trouble)
            }
        }
    }

    fn transfer_mut(&mut self, id: TransferId) -> Option<&mut Transfer> {
        self.transfers.iter_mut().find(|t| t.id == id)
    }

    fn was_received(&self, id: TransferId) -> bool {
        self.received.iter().any(|received| received.id == id)
    }

    /// Lets a pad go whose device went away, unless something with it is still on the water.
    fn let_go(&mut self, id: PeerId) -> bool {
        let gone = self.away.contains(&id) && !self.transfers.iter().any(|t| t.with == id);
        if gone {
            self.away.retain(|away| *away != id);
            self.peers.retain(|peer| peer.id != id);
            self.fresh.remove(&id);
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use pond_core::api::{DeviceKind, Failure};

    use super::*;

    const MIRA: PeerId = PeerId([1; 32]);
    const FILE: TransferId = TransferId([9; 16]);

    fn mira() -> Event {
        Event::Peer(Peer {
            id: MIRA,
            name: "Mira’s MacBook Air".into(),
            kind: DeviceKind::Laptop,
            known: true,
            always_accept: false,
        })
    }

    fn contents() -> Contents {
        Contents {
            names: vec!["harbour.mov".into()],
            items: 1,
            files: 1,
            folders: 0,
            bytes: 100,
        }
    }

    fn offered(accepted: bool) -> Event {
        Event::Offered {
            transfer: FILE,
            from: MIRA,
            contents: contents(),
            words: None,
            accepted,
        }
    }

    fn moving(arrived: u64) -> Event {
        Event::Moving {
            transfer: FILE,
            arrived,
            total: 100,
            speed: 10,
            left: Some(Duration::from_secs(6)),
            stalled: false,
        }
    }

    fn ended(outcome: Outcome) -> Event {
        Event::Ended {
            transfer: FILE,
            outcome,
        }
    }

    fn arrived() -> Event {
        ended(Outcome::Arrived {
            paths: vec!["/tmp/harbour.mov".into()],
        })
    }

    #[test]
    fn a_file_that_is_accepted_ends_on_the_shore() {
        let mut pond = Pond::default();
        assert_eq!(pond.hear(mira()), Some(Happening::Came(MIRA)));
        assert_eq!(pond.hear(offered(false)), Some(Happening::Asked(FILE)));
        assert_eq!(pond.question().map(|t| t.id), Some(FILE));
        assert_eq!(pond.under_way(), 0, "nothing is lost by quitting");
        pond.answer(FILE, Answer::Accept);
        assert!(pond.question().is_none());
        assert_eq!(pond.under_way(), 1);
        pond.hear(moving(48));
        assert_eq!(
            pond.status(MIRA, Moment::ZERO, false),
            Some(("48 of 100 bytes".into(), "6 seconds left".into()))
        );
        assert_eq!(pond.hear(arrived()), Some(Happening::Over(FILE)));
        assert_eq!(pond.transfers()[0].part(), 1.);
        // Its sheet is still on the water, and so the pad says how much has come, not nothing.
        let status = pond.status(MIRA, Moment::ZERO, false).unwrap();
        assert!(status.0.ends_with("of 100 bytes"));
        pond.settle(FILE, Moment::ZERO);
        assert!(pond.transfers().is_empty());
        assert_eq!(pond.received()[0].from, "Mira’s MacBook Air");
    }

    #[test]
    fn a_file_that_was_sent_says_who_has_it_for_a_while() {
        let mut pond = Pond::default();
        pond.hear(mira());
        pond.send(FILE, MIRA, vec!["/tmp/harbour.mov".into()]);
        assert_eq!(pond.transfers()[0].contents.names, ["harbour.mov"]);
        pond.hear(Event::Sending {
            transfer: FILE,
            to: MIRA,
            contents: contents(),
        });
        assert_eq!(pond.transfers().len(), 1);
        pond.hear(ended(Outcome::Arrived { paths: vec![] }));
        let now = Duration::from_secs(20);
        pond.settle(FILE, now);
        assert!(pond.received().is_empty());
        let status = |at| pond.status(MIRA, at, false).map(|(text, _)| text);
        assert_eq!(status(now).as_deref(), Some("Mira has it"));
        assert_eq!(pond.next_change(now), Some(now + FRESH));
        assert_eq!(status(now + FRESH), None);
    }

    #[test]
    fn nothing_that_comes_too_late_or_twice_changes_anything() {
        let mut pond = Pond::default();
        pond.hear(mira());
        // For a transfer nobody has heard of.
        for event in [moving(5), arrived()] {
            assert_eq!(pond.hear(event), None);
        }
        pond.hear(offered(true));
        assert_eq!(pond.hear(offered(false)), None, "the same offer again");
        assert!(pond.question().is_none());
        pond.hear(moving(60));
        pond.hear(ended(Outcome::Failed(Failure::Lost)));
        // Seen red: `Moving` bringing a transfer back that is over.
        pond.hear(moving(80));
        assert_eq!(pond.hear(arrived()), None);
        assert_eq!(
            pond.transfers()[0].stage,
            Stage::Over(Outcome::Failed(Failure::Lost))
        );
        pond.settle(FILE, Moment::ZERO);
        pond.settle(FILE, Moment::ZERO);
        assert!(pond.received().is_empty());
        pond.answer(FILE, Answer::Accept);
        assert!(pond.transfers().is_empty());
    }

    #[test]
    fn a_receiver_that_was_restarted_is_waited_for_again_and_nothing_is_there() {
        let mut pond = Pond::default();
        pond.hear(mira());
        let sending = || Event::Sending {
            transfer: FILE,
            to: MIRA,
            contents: contents(),
        };
        pond.hear(sending());
        pond.hear(moving(60));
        pond.hear(Event::Moving {
            transfer: FILE,
            arrived: 60,
            total: 100,
            speed: 0,
            left: None,
            stalled: true,
        });
        let status = |pond: &Pond| pond.status(MIRA, Moment::ZERO, false).unwrap();
        assert_eq!(status(&pond).0, "Connection lost");
        assert_eq!(pond.hear(sending()), None);
        assert_eq!(status(&pond).0, "Waiting for a yes");
        assert_eq!(pond.transfers()[0].part(), 0.);
        pond.hear(moving(10));
        assert_eq!(status(&pond).0, "10 of 100 bytes");
        // One that always accepts is not asked. It only has less than before.
        pond.hear(moving(4));
        assert_eq!(pond.transfers()[0].arrived, 4);
        pond.hear(ended(Outcome::Failed(Failure::Lost)));
        pond.hear(sending());
        assert!(pond.transfers()[0].is_over(), "what is over stays over");
    }

    #[test]
    fn every_order_of_events_leaves_nothing_behind() {
        // All the orders that five events can come in, two of them impossible for a good engine.
        let events = || {
            [
                mira(),
                offered(false),
                moving(50),
                arrived(),
                Event::Gone(MIRA),
            ]
        };
        let mut orders = 0;
        for code in 0..5usize.pow(5) {
            let order: Vec<usize> = (0..5).map(|n| code / 5usize.pow(n) % 5).collect();
            if (0..5).any(|n| !order.contains(&n)) {
                continue;
            }
            orders += 1;
            let mut pond = Pond::default();
            for at in &order {
                pond.hear(events()[*at].clone());
                assert!(pond.peers().len() <= 1);
                assert!(pond.transfers().len() <= 1);
                pond.status(MIRA, Moment::ZERO, false);
            }
            pond.hear(ended(Outcome::Failed(Failure::Lost)));
            pond.settle(FILE, Moment::ZERO);
            pond.hear(Event::Gone(MIRA));
            assert!(pond.transfers().is_empty(), "{order:?}");
            assert!(pond.peers().is_empty(), "{order:?}");
        }
        assert_eq!(orders, 120);
    }

    #[test]
    fn somebody_who_goes_away_stays_while_a_file_with_them_is_unfinished() {
        let mut pond = Pond::default();
        pond.hear(mira());
        pond.hear(offered(true));
        assert_eq!(pond.hear(Event::Gone(MIRA)), None);
        assert_eq!(pond.peers().len(), 1);
        assert!(!pond.reachable(MIRA));
        pond.hear(mira());
        assert!(pond.reachable(MIRA), "and is simply back");
        pond.hear(Event::Gone(MIRA));
        pond.hear(ended(Outcome::Failed(Failure::Lost)));
        pond.settle(FILE, Moment::ZERO);
        assert!(pond.peers().is_empty());
    }

    #[test]
    fn several_at_once_are_told_in_one_line() {
        let mut pond = Pond::default();
        pond.hear(mira());
        pond.hear(offered(true));
        pond.hear(moving(10));
        let second = TransferId([3; 16]);
        pond.send(second, MIRA, vec!["/tmp/a.pdf".into()]);
        let told = |pond: &Pond| pond.status(MIRA, Moment::ZERO, false).unwrap();
        // One moves and the other waits for a yes, so only the one is on its way.
        assert_eq!(told(&pond).0, "10 of 100 bytes");
        pond.hear(Event::Moving {
            transfer: second,
            arrived: 1,
            total: 100,
            speed: 10,
            left: Some(Duration::from_secs(2)),
            stalled: false,
        });
        assert_eq!(
            told(&pond),
            ("2 on their way".into(), "6 seconds left".into())
        );
        // Seen red: "3 on their way", though this one waits for our answer.
        pond.hear(Event::Offered {
            transfer: TransferId([5; 16]),
            from: MIRA,
            contents: contents(),
            words: None,
            accepted: false,
        });
        assert_eq!(told(&pond).0, "Is asking you");
        pond.answer(TransferId([5; 16]), Answer::Decline);
        assert_eq!(told(&pond).0, "2 on their way", "what was refused isn’t");
        for transfer in [FILE, second] {
            let outcome = Outcome::Failed(Failure::Lost);
            pond.hear(Event::Ended { transfer, outcome });
        }
        assert_eq!(told(&pond).0, "Went away", "until its sheet is home");
        pond.send(TransferId([4; 16]), MIRA, vec!["/tmp/b.pdf".into()]);
        assert_eq!(told(&pond).0, "Waiting for a yes", "nothing moves yet");
    }

    #[test]
    fn trouble_is_told_when_it_changes_and_fine_ends_it() {
        let mut pond = Pond::default();
        assert_eq!(pond.hear(Event::Trouble(Trouble::Fine)), None);
        let offline = || Event::Trouble(Trouble::Offline);
        assert_eq!(pond.hear(offline()), Some(Happening::Trouble));
        assert_eq!(pond.hear(offline()), None);
        assert_eq!(
            pond.hear(Event::Trouble(Trouble::Fine)),
            Some(Happening::Trouble)
        );
        assert_eq!(pond.trouble, None);
    }
}

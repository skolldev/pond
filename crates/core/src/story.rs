//! What the window is told about one transfer, in the order that `api.rs` promises.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_channel::Sender;

use crate::api::{Event, Outcome, TransferId};
use crate::lock;
use crate::pace::Pace;

/// The shortest time between two reports of progress.
const EVERY: Duration = Duration::from_millis(90);
/// The time left stands no longer than this without another byte.
const QUIET: Duration = Duration::from_secs(2);

pub struct Story {
    id: TransferId,
    events: Sender<Event>,
    told: Mutex<Told>,
}

#[derive(Default)]
struct Told {
    total: u64,
    arrived: u64,
    stalled: bool,
    /// How long it will take was told, and still stands.
    timed: bool,
    last: Option<Instant>,
    /// When bytes came of which nothing was told, because the last report was too recent.
    untold: Option<Instant>,
    pace: Pace,
    ended: bool,
}

impl Told {
    fn is_due(&self, now: Instant) -> bool {
        self.last.is_some_and(|last| now - last >= EVERY)
    }
}

impl Story {
    pub fn new(id: TransferId, total: u64, events: Sender<Event>) -> Self {
        Self {
            id,
            events,
            told: Mutex::new(Told {
                total,
                ..Told::default()
            }),
        }
    }

    pub fn measured(&self, total: u64) {
        lock(&self.told).total = total;
    }

    /// Tells `event`, unless the end was told already.
    pub fn tell(&self, event: Event) {
        let told = lock(&self.told);
        if !told.ended {
            let _ = self.events.try_send(event);
        }
    }

    /// `arrived` bytes are written, and there is a connection.
    pub fn moving(&self, arrived: u64) {
        let now = Instant::now();
        let mut told = lock(&self.told);
        let is_change = told.stalled || told.last.is_none();
        told.stalled = false;
        let before = told.arrived;
        told.arrived = before.max(arrived.min(told.total));
        if told.arrived > before || is_change {
            told.untold = Some(now);
        }
        if is_change || told.arrived == told.total || told.is_due(now) {
            self.progress(&mut told, now);
        }
    }

    /// The receiver said yes, and has `arrived` bytes. Those are fewer than before if it was
    /// restarted in between, and then they are the truth.
    pub fn goes_on_from(&self, arrived: u64) {
        {
            let mut told = lock(&self.told);
            if arrived < told.arrived {
                told.arrived = arrived;
                told.last = None;
                told.pace.forget();
            }
        }
        self.moving(arrived);
    }

    /// The receiver was restarted and asks again, so all of it begins anew, with `event`.
    pub fn begins_again(&self, event: Event) {
        let mut told = lock(&self.told);
        if told.ended {
            return;
        }
        *told = Told {
            total: told.total,
            ..Told::default()
        };
        let _ = self.events.try_send(event);
    }

    /// To be called now and then. Tells what came too soon after the last report, for it may be the
    /// last for a while. Takes the time left back when nothing arrives any more. True while files
    /// are on their way.
    pub fn look(&self) -> bool {
        let now = Instant::now();
        let mut told = lock(&self.told);
        if told.is_due(now) {
            self.progress(&mut told, now);
        }
        if told.timed && told.last.is_some_and(|last| now - last >= QUIET) {
            told.pace.forget();
            self.report(&mut told, now);
        }
        told.last.is_some() && !told.stalled && !told.ended
    }

    /// The connection was lost, and is being looked for again.
    pub fn stalled(&self) {
        let mut told = lock(&self.told);
        if !told.stalled {
            told.stalled = true;
            told.pace.forget();
            self.report(&mut told, Instant::now());
        }
    }

    /// Tells of the bytes that came, if there are any that were not told of.
    fn progress(&self, told: &mut Told, now: Instant) {
        if let Some(came) = told.untold {
            told.pace.note(came, told.arrived);
            self.report(told, now);
        }
    }

    fn report(&self, told: &mut Told, now: Instant) {
        told.untold = None;
        if told.ended {
            return;
        }
        let arrived = told.arrived;
        let left = told.pace.left(told.total - arrived);
        told.last = Some(now);
        told.timed = left.is_some();
        let _ = self.events.try_send(Event::Moving {
            transfer: self.id,
            arrived,
            total: told.total,
            speed: told.pace.speed(),
            left,
            stalled: told.stalled,
        });
    }

    /// The end. Only the first one is told.
    pub fn end(&self, outcome: Outcome) {
        let mut told = lock(&self.told);
        if told.ended {
            return;
        }
        // Whoever watched the bytes sees the last of them arrive.
        if matches!(outcome, Outcome::Arrived { .. })
            && (told.arrived < told.total || told.last.is_none())
        {
            told.arrived = told.total;
            told.stalled = false;
            self.report(&mut told, Instant::now());
        }
        told.ended = true;
        let _ = self.events.try_send(Event::Ended {
            transfer: self.id,
            outcome,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_that_no_longer_holds_is_taken_back_once() {
        let (events, seen) = async_channel::unbounded();
        let story = Story::new(TransferId([0; 16]), 100, events);
        story.moving(1);
        assert!(story.look());
        {
            let mut told = lock(&story.told);
            told.timed = true;
            told.last = Some(Instant::now() - QUIET);
        }
        assert!(story.look() && story.look());
        let left = std::iter::from_fn(|| seen.try_recv().ok()).map(|event| match event {
            Event::Moving { arrived, left, .. } => (arrived, left),
            other => panic!("{other:?}"),
        });
        assert_eq!(left.collect::<Vec<_>>(), [(1, None), (1, None)]);
        story.stalled();
        assert!(!story.look());
    }

    #[test]
    fn the_last_bytes_before_a_pause_are_told_too() {
        let (events, seen) = async_channel::unbounded();
        let story = Story::new(TransferId([0; 16]), 100, events);
        let arrived = || {
            let events = std::iter::from_fn(|| seen.try_recv().ok());
            let arrived = events.map(|event| match event {
                Event::Moving { arrived, .. } => arrived,
                other => panic!("{other:?}"),
            });
            arrived.collect::<Vec<_>>()
        };
        story.moving(1);
        // As if the last report were only just made, however slow this machine is.
        lock(&story.told).last = Some(Instant::now() + QUIET);
        story.moving(60);
        story.look();
        assert_eq!(arrived(), [1], "not so soon after the first");
        let came = lock(&story.told).untold;
        lock(&story.told).last = Some(Instant::now() - EVERY);
        story.look();
        story.look();
        assert_eq!(arrived(), [60]);
        // The speed goes by when they came, not by when that was told.
        assert_eq!(lock(&story.told).pace.latest(), came);
    }

    #[test]
    fn it_goes_back_only_when_the_receiver_begins_afresh() {
        let (events, seen) = async_channel::unbounded();
        let story = Story::new(TransferId([0; 16]), 100, events);
        for (arrived, told) in [(60, 60), (60, 60), (10, 10)] {
            story.goes_on_from(arrived);
            let event = std::iter::from_fn(|| seen.try_recv().ok()).last();
            assert!(event.is_none_or(
                |event| matches!(event, Event::Moving { arrived, .. } if arrived == told)
            ));
            assert_eq!(lock(&story.told).arrived, told);
        }
    }

    #[test]
    fn progress_never_goes_down_and_nothing_follows_the_end() {
        let (events, seen) = async_channel::unbounded();
        let story = Story::new(TransferId([0; 16]), 100, events);
        story.moving(60);
        story.stalled();
        story.moving(20);
        story.end(Outcome::Arrived { paths: vec![] });
        story.moving(100);
        story.stalled();
        story.end(Outcome::Declined);
        drop(story);
        let mut arrived = Vec::new();
        let mut last = None;
        while let Ok(event) = seen.try_recv() {
            if let Event::Moving {
                arrived: bytes,
                stalled,
                ..
            } = event
            {
                arrived.push((bytes, stalled));
            }
            last = Some(event);
        }
        assert_eq!(
            arrived,
            [(60, false), (60, true), (60, false), (100, false)]
        );
        assert!(matches!(
            last,
            Some(Event::Ended {
                outcome: Outcome::Arrived { .. },
                ..
            })
        ));
    }
}

//! What devices that we don't know may take up: places for their questions, and memory for their
//! offers.
//!
//! Whoever calls learns the two words before anybody sees them. So each question is also a guess
//! at the words that somebody else has on their screen, and guesses have to be scarce. Hanging up
//! or cancelling gives no place back: it stays taken for as long as [`REST`]. Only the user's
//! answer frees one at once.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::api::PeerId;
use crate::lock;

/// How many may be sending an offer at once.
const OFFERING: usize = 8;
/// How many places there are for questions. Each stranger has one question at a time.
const ASKING: usize = 8;
/// How long a place stays taken after its question ended without an answer.
const REST: Duration = Duration::from_secs(600);
/// How long one stranger waits after its first such question. Twice as long after each further one.
/// Somebody who took the wrong file and starts again hardly notices.
const PAUSE: Duration = Duration::from_secs(2);
/// How many bytes all their offers together may have, those that come in and those that wait for
/// an answer. Twice the longest, so that one that waits can be made again after a break.
const BYTES: usize = 128 << 20;
/// So much of each offer doesn't count, so that a huge one never keeps a small one out.
const FREE: usize = 64 << 10;

#[derive(Default)]
pub struct Strangers(Arc<Mutex<Taken>>);

#[derive(Default)]
struct Taken {
    offering: usize,
    asking: HashSet<PeerId>,
    /// Whose questions ended without an answer, and when. Oldest first.
    unanswered: Vec<(PeerId, Instant)>,
    bytes: usize,
}

impl Strangers {
    /// A place for somebody who starts to send an offer.
    pub fn may_offer(&self) -> Option<Place> {
        let mut taken = lock(&self.0);
        (taken.offering < OFFERING).then(|| {
            taken.offering += 1;
            Place {
                taken: self.0.clone(),
                holds: Holds::Offer,
                bytes: 0,
            }
        })
    }
}

impl Taken {
    fn may_ask(&mut self, id: PeerId, now: Instant) -> bool {
        self.unanswered
            .retain(|(_, since)| now.duration_since(*since) < REST);
        let theirs = self.unanswered.iter().filter(|(theirs, _)| *theirs == id);
        let is_resting = theirs.clone().next_back().is_some_and(|(_, last)| {
            let pause = PAUSE * 2_u32.pow(theirs.count() as u32 - 1);
            now.duration_since(*last) < pause
        });
        !is_resting && self.asking.len() + self.unanswered.len() < ASKING && self.asking.insert(id)
    }
}

/// A stranger's place, from the start of its offer to the answer.
pub struct Place {
    taken: Arc<Mutex<Taken>>,
    holds: Holds,
    bytes: usize,
}

/// What it gives back when it is dropped.
enum Holds {
    /// The offer comes in.
    Offer,
    Question(PeerId),
    /// The question was answered.
    Nothing,
}

impl Place {
    /// So many more bytes of the offer came. False if there is no room for them.
    pub fn grow(&mut self, bytes: usize) -> bool {
        let counted = |bytes: usize| bytes.saturating_sub(FREE);
        let more = counted(self.bytes + bytes) - counted(self.bytes);
        let mut taken = lock(&self.taken);
        if taken.bytes + more > BYTES {
            return false;
        }
        taken.bytes += more;
        self.bytes += bytes;
        true
    }

    /// The offer is whole, and `id` wants an answer to it. From here on it costs a place, however
    /// it ends, unless the user answers.
    pub fn ask(&mut self, id: PeerId) -> bool {
        let mut taken = lock(&self.taken);
        if !taken.may_ask(id, Instant::now()) {
            return false;
        }
        taken.offering -= 1;
        self.holds = Holds::Question(id);
        true
    }

    /// The user has seen the question and answered it.
    pub fn answered(mut self) {
        if let Holds::Question(id) = self.holds {
            lock(&self.taken).asking.remove(&id);
            self.holds = Holds::Nothing;
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = lock(&self.taken);
        taken.bytes -= self.bytes.saturating_sub(FREE);
        match self.holds {
            Holds::Offer => taken.offering -= 1,
            Holds::Question(id) => {
                taken.asking.remove(&id);
                taken.unanswered.push((id, Instant::now()));
            }
            Holds::Nothing => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(number: u8) -> PeerId {
        PeerId([number; 32])
    }

    #[test]
    fn questions_that_nobody_answered_keep_their_places_for_a_while() {
        let strangers = Strangers::default();
        for number in 0..ASKING as u8 {
            assert!(strangers.may_offer().unwrap().ask(id(number)));
        }
        assert!(!strangers.may_offer().unwrap().ask(id(99)));
        let mut taken = lock(&strangers.0);
        let later = Instant::now() + REST;
        assert!(taken.asking.is_empty() && taken.offering == 0);
        assert!(!taken.may_ask(id(99), later - Duration::from_secs(5)));
        assert!(taken.may_ask(id(99), later));
    }

    #[test]
    fn an_answer_frees_the_place_at_once() {
        let strangers = Strangers::default();
        for _ in 0..3 * ASKING {
            let mut place = strangers.may_offer().unwrap();
            assert!(place.ask(id(1)));
            assert!(!strangers.may_offer().unwrap().ask(id(1)), "one each");
            place.answered();
        }
        assert_eq!(lock(&strangers.0).offering, 0);
    }

    #[test]
    fn one_stranger_waits_longer_after_each_question_it_took_back() {
        let mut taken = Taken::default();
        let mut now = Instant::now();
        for pause in [0, 2, 4, 8, 16] {
            let pause = Duration::from_secs(pause);
            assert!(pause.is_zero() || !taken.may_ask(id(1), now + pause / 2));
            now += pause;
            assert!(taken.may_ask(id(1), now), "after {pause:?}");
            taken.asking.clear();
            taken.unanswered.push((id(1), now));
        }
        assert!(taken.may_ask(id(2), now), "others needn't wait");
    }

    #[test]
    fn offers_share_their_memory_and_small_ones_always_fit() {
        let strangers = Strangers::default();
        let mut huge = strangers.may_offer().unwrap();
        assert!(huge.grow(BYTES + FREE));
        assert!(!huge.grow(1));
        let mut other = strangers.may_offer().unwrap();
        assert!(other.grow(FREE) && !other.grow(1));
        drop(huge);
        assert!(other.grow(BYTES));
        drop(other);
        assert_eq!(lock(&strangers.0).bytes, 0);
    }
}

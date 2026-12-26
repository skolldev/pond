//! How fast it goes, and how long it will still take.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Speed is told over this long: short enough to follow a change, long enough not to flicker.
const WINDOW: Duration = Duration::from_secs(3);
/// Nothing is said about the time left before this much of the transfer has been seen.
const SURE: Duration = Duration::from_millis(800);
/// Longer than this without a byte is a pause, unless bytes come as rarely as that anyway.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Pace {
    seen: VecDeque<(Instant, u64)>,
}

impl Pace {
    /// `arrived` bytes were there at `now`.
    pub fn note(&mut self, now: Instant, arrived: u64) {
        if self.is_after_pause(now) {
            self.forget();
        }
        self.seen.push_back((now, arrived));
        while self.seen.len() > 2 && now.duration_since(self.seen[1].0) >= WINDOW {
            self.seen.pop_front();
        }
    }

    /// The network held its breath. Counted in, the pause would turn half a minute into ten.
    fn is_after_pause(&self, now: Instant) -> bool {
        let (Some(first), Some(last)) = (self.seen.front(), self.seen.back()) else {
            return false;
        };
        let steps = self.seen.len() as u32 - 1;
        let usual = last.0.duration_since(first.0).checked_div(steps);
        now.duration_since(last.0) > PAUSE.max(usual.unwrap_or(PAUSE) * 2)
    }

    /// Starts over, as after a break, so that the time without a connection doesn't count.
    pub fn forget(&mut self) {
        self.seen.clear();
    }

    /// When the last bytes that count came.
    #[cfg(test)]
    pub fn latest(&self) -> Option<Instant> {
        self.seen.back().map(|seen| seen.0)
    }

    /// Bytes a second lately.
    pub fn speed(&self) -> u64 {
        let Some((time, bytes)) = self.stretch() else {
            return 0;
        };
        (bytes as f64 / time.as_secs_f64()) as u64
    }

    /// How long `rest` bytes take at that speed.
    pub fn left(&self, rest: u64) -> Option<Duration> {
        let (time, _) = self.stretch()?;
        let speed = self.speed();
        (time >= SURE && speed > 0).then(|| Duration::from_secs(rest.div_ceil(speed)))
    }

    fn stretch(&self) -> Option<(Duration, u64)> {
        let (first, last) = (self.seen.front()?, self.seen.back()?);
        let time = last.0.duration_since(first.0);
        (!time.is_zero()).then(|| (time, last.1.saturating_sub(first.1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_follows_the_last_seconds_and_a_break_is_not_counted() {
        let start = Instant::now();
        let at = |tenths: u64| start + Duration::from_millis(tenths * 100);
        let mut pace = Pace::default();
        assert_eq!((pace.speed(), pace.left(10)), (0, None));
        pace.note(at(0), 0);
        pace.note(at(1), 100);
        assert_eq!((pace.speed(), pace.left(1000)), (1000, None));
        for tenth in 2..=50 {
            pace.note(at(tenth), tenth * 100);
        }
        assert_eq!(pace.left(2500), Some(Duration::from_secs(3)));
        // Twice as fast from here on: after a window of it, nothing remembers the slow part.
        for tenth in 51..=90 {
            pace.note(at(tenth), 5000 + (tenth - 50) * 200);
        }
        assert_eq!(pace.speed(), 2000);
        pace.forget();
        pace.note(at(900), 13000);
        pace.note(at(901), 13050);
        assert_eq!(pace.speed(), 500);
    }

    #[test]
    fn a_pause_is_not_counted_but_slow_steps_are() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut pace = Pace::default();
        for step in 0..=30 {
            pace.note(at(step * 100), step * 100);
        }
        assert_eq!(pace.left(30_000), Some(Duration::from_secs(30)));
        // It said ten minutes here.
        pace.note(at(8000), 3100);
        assert_eq!(pace.left(30_000), None);
        for step in 1..=10 {
            pace.note(at(8000 + step * 100), 3100 + step * 100);
        }
        assert_eq!(pace.left(30_000), Some(Duration::from_secs(30)));
        let mut pace = Pace::default();
        for step in 0..=5 {
            pace.note(at(step * 1400), step * 1400);
        }
        assert_eq!(pace.speed(), 1000);
    }
}

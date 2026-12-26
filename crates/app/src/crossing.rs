//! A sheet on its way across the water: where it is, is how much has arrived.

use gpui::SpringConfig;

use crate::layout::Spot;

/// The fastest a sheet crosses a pond of ordinary size, in logical pixels a second. A file that
/// took 4 ms still gets a crossing that can be seen, of under a second.
const FASTEST: f32 = 330.;
/// The longest that a crossing takes for its own sake, in seconds: a wider pond is crossed faster.
const LONGEST: f32 = 0.95;
/// Word comes ten times a second. The sheet follows it smoothly, a moment behind.
const FOLLOW: SpringConfig = SpringConfig::new(70., 16.7, 1.);

/// The way from one pad to another: a slight curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    from: Spot,
    bend: Spot,
    to: Spot,
    length: f32,
}

impl Way {
    /// `lean` is how far it swings out to its right, as a part of its length. Two that go at once
    /// lean differently, and so do the two directions, so they never lie on one another.
    pub fn new(from: Spot, to: Spot, lean: f32) -> Self {
        let middle = from.toward(to, 0.5);
        let bend = Spot::new(
            middle.x - (to.y - from.y) * lean,
            middle.y + (to.x - from.x) * lean,
        );
        let mut way = Self {
            from,
            bend,
            to,
            length: 0.,
        };
        let points: Vec<Spot> = (0..=16).map(|n| way.at(n as f32 / 16.)).collect();
        way.length = points.windows(2).map(|two| two[0].distance(two[1])).sum();
        way
    }

    /// Where `part` of the way is.
    pub fn at(&self, part: f32) -> Spot {
        self.from
            .toward(self.bend, part)
            .toward(self.bend.toward(self.to, part), part)
    }

    #[cfg(test)]
    fn length(&self) -> f32 {
        self.length
    }

    /// The fastest part of the way in a second.
    fn fastest(&self) -> f32 {
        let length = self.length.max(1.);
        (FASTEST / length).max(1. / LONGEST)
    }
}

/// How far along a sheet is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Crossing {
    part: f32,
    /// Parts of the way a second.
    speed: f32,
}

impl Crossing {
    pub fn at(part: f32) -> Self {
        Self { part, speed: 0. }
    }

    pub fn part(&self) -> f32 {
        self.part
    }

    /// Whether it is under way, rather than resting on the water.
    pub fn moves(&self) -> bool {
        self.speed.abs() > 0.0008
    }

    /// Lets `seconds` pass while `arrived` of the file, from 0 to 1, is there. The sheet never goes
    /// too fast, and never gets ahead of the bytes. It goes back only if they do, because the
    /// other side has to begin afresh.
    pub fn step(&mut self, arrived: f32, way: &Way, seconds: f32) {
        if seconds <= 0. {
            return;
        }
        let arrived = arrived.clamp(0., 1.);
        if arrived >= 1. {
            // Everything is there, so nothing is left to wait for: it goes on at full speed.
            let fastest = way.fastest();
            self.speed += (fastest - self.speed) * (1. - (-seconds * 12.).exp());
            self.part = (self.part + self.speed.min(fastest) * seconds).min(1.);
            if self.part >= 1. {
                self.speed = 0.;
            }
            return;
        }
        if self.part - arrived > 0.0004 {
            self.speed = self.speed.min(0.);
            self.drift(arrived, way, seconds);
            return;
        }
        let state = gpui::SpringState {
            position: self.part,
            velocity: self.speed,
        };
        let next = FOLLOW.step(state, arrived, seconds);
        let most = way.fastest() * seconds;
        let before = self.part;
        self.part = next
            .position
            .clamp(before, before + most)
            .min(arrived.max(before));
        self.speed = (self.part - before) / seconds;
        if arrived - self.part < 0.0004 {
            self.speed = 0.;
        }
    }

    /// Lets `seconds` pass on the way back to who sent it, and says whether it is there.
    pub fn back(&mut self, way: &Way, seconds: f32) -> bool {
        self.drift(0., way, seconds);
        self.part <= 0.
    }

    /// Not in a hurry: it slows down as it comes near `to`, which lies behind it.
    fn drift(&mut self, to: f32, way: &Way, seconds: f32) {
        let fastest = way.fastest() * 0.62;
        let wish = -((self.part - to) * 2.6 + 0.05).min(fastest);
        self.speed += (wish - self.speed) * (1. - (-seconds * 7.).exp());
        self.part = (self.part + self.speed * seconds).max(to);
        if self.part <= to {
            self.speed = 0.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1. / 60.;

    fn way() -> Way {
        Way::new(Spot::new(430., 500.), Spot::new(250., 200.), 0.14)
    }

    #[test]
    fn a_way_starts_and_ends_at_its_pads_and_swings_out_between() {
        let way = way();
        assert_eq!(way.at(0.), Spot::new(430., 500.));
        assert_eq!(way.at(1.), Spot::new(250., 200.));
        let straight = Spot::new(340., 350.);
        assert!(way.at(0.5).distance(straight) > 15.);
        assert!(way.length() > 349. && way.length() < 380.);
    }

    #[test]
    fn a_file_that_is_there_at_once_still_crosses_in_under_a_second_and_never_too_fast() {
        for (to, longest) in [(Spot::new(250., 200.), 1.3), (Spot::new(1300., 60.), 1.3)] {
            let way = Way::new(Spot::new(430., 500.), to, 0.14);
            let (mut crossing, mut frames) = (Crossing::default(), 0);
            while crossing.part() < 1. {
                let before = way.at(crossing.part());
                crossing.step(1., &way, FRAME);
                let moved = way.at(crossing.part()).distance(before);
                let most = FASTEST.max(way.length() / LONGEST) * FRAME;
                assert!(moved <= most * 1.15, "{moved} px in a frame");
                frames += 1;
                assert!((frames as f32 * FRAME) < longest);
            }
            assert!(frames as f32 * FRAME > 0.6);
        }
    }

    #[test]
    fn the_sheet_is_never_ahead_of_the_bytes_and_never_goes_back() {
        let way = way();
        let mut crossing = Crossing::default();
        let mut last = 0.;
        // Word comes every sixth frame, unevenly, and stops for a while in the middle.
        let mut arrived = 0f32;
        for frame in 0..600 {
            if frame % 6 == 0 && !(200..320).contains(&frame) {
                arrived = (arrived + 0.004 * (frame % 5) as f32).min(0.99);
            }
            crossing.step(arrived, &way, FRAME);
            // Seen red: following with a spring that overshoots, and without the limit.
            assert!(crossing.part() <= arrived);
            assert!(crossing.part() >= last);
            last = crossing.part();
            if frame == 319 {
                assert!(!crossing.moves(), "it stops when nothing comes");
            }
        }
        assert!(arrived - last < 0.03, "and it is not far behind either");
    }

    #[test]
    fn when_all_begins_afresh_it_drifts_back_to_where_the_bytes_are() {
        let way = way();
        for to in [0., 0.2] {
            let mut crossing = Crossing::default();
            for _ in 0..240 {
                crossing.step(0.7, &way, FRAME);
            }
            let (mut last, mut seconds) = (crossing.part(), 0.);
            assert!(last > 0.69);
            while crossing.part() > to + 0.001 {
                crossing.step(to, &way, FRAME);
                seconds += FRAME;
                assert!(crossing.part() < last && crossing.part() >= to);
                assert!(last - crossing.part() <= way.fastest() * FRAME, "no jump");
                last = crossing.part();
                assert!(seconds < 4.);
            }
            crossing.step(to, &way, FRAME);
            crossing.step(to, &way, FRAME);
            assert!(!crossing.moves(), "and it rests there");
            for _ in 0..240 {
                crossing.step(0.9, &way, FRAME);
            }
            assert!(crossing.part() > 0.89, "then it sets out again");
        }
    }

    #[test]
    fn it_crosses_alike_at_any_frame_rate() {
        let way = way();
        let run = |rate: usize| {
            let mut crossing = Crossing::default();
            for _ in 0..rate / 2 {
                crossing.step(0.6, &way, 1. / rate as f32);
            }
            crossing.part()
        };
        assert!((run(30) - run(120)).abs() < 0.02);
    }

    #[test]
    fn what_was_refused_drifts_home_slower_than_it_came() {
        let way = way();
        let mut crossing = Crossing::at(0.5);
        let mut seconds = 0.;
        while !crossing.back(&way, FRAME) {
            seconds += FRAME;
            assert!(seconds < 4.);
        }
        assert!(seconds > 0.8);
        assert_eq!(crossing.part(), 0.);
    }
}

//! Which way over the water a file takes: beside the others that go between the same two, and clear
//! of everybody whom it isn't for.

use std::f32::consts::{FRAC_PI_2, PI};

use crate::crossing::Way;
use crate::layout::{Place, Spot};

/// Where sheets start around a pad, as angles off the straight line from you to them: right and
/// left of it in turn. Each is a sheet's width from the next.
const BERTHS: [f32; 7] = [0.16, -0.26, 0.58, -0.68, 1.0, -1.10, 1.42];
/// How far from straight up a sheet may lie beside your own pad. Further round is the shore, and
/// then the window's edge.
const OVER_THE_SHORE: f32 = 0.95;
/// How far each sheet of a pile lies outside the one under it.
const PILED: f32 = 11.;
/// The water that a sheet likes between itself and a pad it only passes.
const CLEAR: f32 = 20.;
/// How far from each other two sheets lie at least that don't cover each other much.
const APART: f32 = 34.;

/// What tells one way from the others between the same two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Route {
    pub berth: usize,
    /// How many sheets lie under it where it starts.
    pub under: usize,
    /// How far it swings out to the right as seen from you, as a part of its length.
    pub lean: f32,
}

/// Where another sheet starts or ends at your pad, and two spots on, to the middle of its way.
pub type Other = [Spot; 3];

/// The two ends of a crossing.
#[derive(Clone, Copy, Debug)]
pub struct Ends {
    pub you: Place,
    pub them: Place,
    pub sending: bool,
}

impl Ends {
    /// From you to them, in radians clockwise from the right.
    fn straight(&self) -> f32 {
        let (you, them) = (self.you.spot, self.them.spot);
        (them.y - you.y).atan2(them.x - you.x)
    }

    /// Whether a sheet that starts at this berth can be seen and reached.
    fn has(&self, berth: usize) -> bool {
        !self.sending || (self.straight() + BERTHS[berth] + FRAC_PI_2).abs() <= OVER_THE_SHORE
    }

    /// The way that `route` takes between where the two are now.
    pub fn way(&self, route: Route) -> Way {
        let Self { you, them, sending } = *self;
        let straight = self.straight();
        let off = BERTHS[route.berth];
        let piled = PILED * route.under as f32;
        let at_you = |angle: f32, off: f32| {
            let most = OVER_THE_SHORE;
            edge(you, angle.clamp(-FRAC_PI_2 - most, -FRAC_PI_2 + most), off)
        };
        // At their pad the same side lies the other way round.
        let at_them = |off: f32, out: f32| edge(them, straight + PI - off, out);
        if sending {
            let to = at_them(off * 0.4, -them.radius * 0.18);
            Way::new(at_you(straight + off, 22. + piled), to, route.lean)
        } else {
            let to = at_you(straight + off * 0.6, 18.);
            Way::new(at_them(off, 17. + piled), to, -route.lean)
        }
    }

    /// What another sheet has to keep beside.
    pub fn told(&self, way: &Way) -> Other {
        [0., 0.25, 0.5].map(|part| way.at(if self.sending { part } else { 1. - part }))
    }

    /// The first good way beside those `taken` between the same two, and beside all `sheets`.
    pub fn choose(&self, taken: &[Route], sheets: &[Other], others: &[Place]) -> Route {
        let berths = || 0..BERTHS.len();
        let under = |berth: usize| taken.iter().filter(|route| route.berth == berth).count();
        let free = berths().filter(|berth| self.has(*berth) && under(*berth) == 0);
        let free = free.map(|berth| Route {
            berth,
            under: 0,
            lean: 0.,
        });
        if let Some(best) = self.clearest(free, sheets, others) {
            return best;
        }
        // Everywhere lies one already, so it goes onto the smallest pile.
        let berth = berths()
            .filter(|berth| self.has(*berth))
            .min_by_key(|berth| under(*berth))
            .unwrap_or(0);
        let route = Route {
            berth,
            under: under(berth),
            lean: 0.,
        };
        self.lean(route, others)
    }

    /// The same route with the lean that keeps it clearest of the others where they are now.
    pub fn lean(&self, route: Route, others: &[Place]) -> Route {
        self.clearest([route].into_iter(), &[], others)
            .unwrap_or(route)
    }

    /// The first of `routes`, each with every lean, that keeps clear of `others` and beside the
    /// other `sheets`. Pads matter more: if none does both, it only keeps clear of them, or else is
    /// the one that comes least close to any.
    fn clearest(
        &self,
        routes: impl Iterator<Item = Route>,
        sheets: &[Other],
        others: &[Place],
    ) -> Option<Route> {
        // The least room to a pad, and then to a sheet. More than enough counts as enough.
        let mut best: Option<((f32, f32), Route)> = None;
        for route in routes {
            let side = BERTHS[route.berth].signum();
            // The further out it starts, the further out it goes.
            let more = 0.15 * (route.berth / 2) as f32;
            for lean in [0.13, -0.13, 0.30, -0.30f32] {
                let lean = side * (lean + more.copysign(lean));
                let route = Route { lean, ..route };
                let way = self.way(route);
                let told = self.told(&way);
                let beside = sheets
                    .iter()
                    .flat_map(|other| told.iter().zip(other).map(|(a, b)| a.distance(*b)))
                    .fold(APART, f32::min);
                let is = (room(&way, others).min(CLEAR), beside);
                if is == (CLEAR, APART) {
                    return Some(route);
                }
                if best.is_none_or(|(most, _)| is > most) {
                    best = Some((is, route));
                }
            }
        }
        best.map(|(_, route)| route)
    }
}

/// How close a way comes to the nearest of `others`, from the middle of the sheet to their rim.
fn room(way: &Way, others: &[Place]) -> f32 {
    let spots = (0..=16).map(|n| way.at(n as f32 / 16.));
    spots
        .flat_map(|spot| {
            others
                .iter()
                .map(move |pad| spot.distance(pad.spot) - pad.radius)
        })
        .fold(f32::MAX, f32::min)
}

fn edge(place: Place, angle: f32, off: f32) -> Spot {
    Spot::new(
        place.spot.x + angle.cos() * (place.radius + off),
        place.spot.y + angle.sin() * (place.radius + off),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::you;

    fn place(x: f32, y: f32) -> Place {
        Place {
            spot: Spot::new(x, y),
            radius: 60.,
        }
    }

    fn ends(sending: bool, them: Place, size: (f32, f32)) -> Ends {
        Ends {
            you: you(size.0, size.1),
            them,
            sending,
        }
    }

    fn ten(ends: Ends) -> Vec<Spot> {
        let mut taken = Vec::new();
        for _ in 0..10 {
            taken.push(ends.choose(&taken, &[], &[]));
        }
        taken.iter().map(|r| ends.way(*r).at(0.)).collect()
    }

    #[test]
    fn ten_that_wait_at_your_pad_all_lie_over_the_shore_where_the_pointer_gets_them() {
        for size in [(860., 600.), (520., 440.), (1400., 900.)] {
            // Somebody far to either side, and straight ahead.
            for x in [70., size.0 / 2., size.0 - 70.] {
                let starts = ten(ends(true, place(x, size.1 * 0.5), size));
                for (at, one) in starts.iter().enumerate() {
                    // Seen red: going on round the pad, where the fifth is under the edge.
                    assert!(one.y + 25. < size.1 - 28., "{size:?}, {x}: {one:?}");
                    for two in &starts[at + 1..] {
                        assert!(one.distance(*two) > 10., "each shows an edge of its own");
                    }
                }
            }
        }
    }

    #[test]
    fn a_way_goes_round_a_pad_that_lies_between() {
        let ends = ends(true, place(430., 120.), (860., 600.));
        let straight = ends.way(ends.choose(&[], &[], &[]));
        // Somebody sits just where it would swing out to.
        let at = straight.at(0.5);
        let between = place(at.x + 40., at.y);
        assert!(room(&straight, &[between]) < 0.);
        let round = ends.way(ends.choose(&[], &[], &[between]));
        assert!(room(&round, &[between]) >= CLEAR);
    }

    #[test]
    fn what_goes_and_what_comes_dont_lie_on_one_another() {
        let size = (860., 600.);
        let them = place(300., 180.);
        let (goes, comes) = (ends(true, them, size), ends(false, them, size));
        let mut taken = vec![goes.choose(&[], &[], &[])];
        taken.push(comes.choose(&taken, &[], &[]));
        taken.push(goes.choose(&taken, &[], &[]));
        let ways = [goes.way(taken[0]), comes.way(taken[1]), goes.way(taken[2])];
        for (one, two) in [(0, 1), (0, 2), (1, 2)] {
            let there = |n: usize, part: f32| {
                let part = if n == 1 { 1. - part } else { part };
                ways[n].at(part)
            };
            let apart = there(one, 0.5).distance(there(two, 0.5));
            assert!(apart > 30., "{one} and {two}: {apart}");
        }
    }

    #[test]
    fn two_for_different_people_dont_start_on_one_another() {
        let size = (860., 600.);
        let one = ends(true, place(300., 180.), size);
        let two = ends(true, place(320., 60.), size);
        let first = one.way(one.choose(&[], &[], &[]));
        let start = |sheets: &[Other]| two.way(two.choose(&[], sheets, &[])).at(0.);
        assert!(start(&[]).distance(first.at(0.)) < APART, "they would");
        assert!(start(&[one.told(&first)]).distance(first.at(0.)) >= APART);
    }

    #[test]
    fn a_way_starts_and_ends_at_the_two_pads() {
        let size = (860., 600.);
        for sending in [true, false] {
            let ends = ends(sending, place(300., 180.), size);
            let way = ends.way(ends.choose(&[], &[], &[]));
            let (you, them) = if sending { (0., 1.) } else { (1., 0.) };
            assert!(way.at(you).distance(ends.you.spot) < ends.you.radius + 30.);
            assert!(way.at(them).distance(ends.them.spot) < 60. + 30.);
        }
    }
}

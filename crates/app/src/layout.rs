//! Where everybody floats.
//!
//! A device's place comes from its identity, so it is in the same place tomorrow. The places are
//! worked out from nothing but who is here and how big the pond is: everyone is drawn to their own
//! spot, and then makes room for the others, the edges and you.

use pond_core::api::PeerId;

/// Somewhere on the water, in logical pixels from the window's upper left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

impl Spot {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance(self, to: Self) -> f32 {
        (self.x - to.x).hypot(self.y - to.y)
    }

    /// The spot `part` of the way to another.
    pub fn toward(self, to: Self, part: f32) -> Self {
        Self::new(
            self.x + (to.x - self.x) * part,
            self.y + (to.y - self.y) * part,
        )
    }
}

/// Where a pad floats, and how big it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub spot: Spot,
    pub radius: f32,
}

/// The window's buttons and a little air.
const TOP: f32 = 44.;
const SIDE: f32 = 22.;
/// Water between two pads that must not close, whatever happens.
pub const GAP: f32 = 9.;
/// Where received files rest.
pub const SHORE: f32 = 88.;

/// Where a slip with words lies, over your own pad.
const WORDS: f32 = 74.;

/// Your own pad, half resting on the bottom edge.
pub fn you(width: f32, height: f32) -> Place {
    let radius = (width.min(height * 1.25) * 0.125).clamp(80., 104.);
    Place {
        spot: Spot::new(width / 2., height - radius * 0.30),
        radius,
    }
}

/// How big the others are, before their own small differences.
fn radius(peers: usize, width: f32, height: f32) -> f32 {
    let room = (width - 2. * SIDE) * (height * 0.70 - TOP);
    let share = (room / (peers.max(1) as f32 * std::f32::consts::PI)).sqrt();
    let most = (width.min(height * 1.25) * 0.112).clamp(56., 84.);
    (share * 0.64).clamp(43., most)
}

/// A place for each of `peers`, who come with their size against the others.
pub fn places(peers: &[(PeerId, f32)], width: f32, height: f32) -> Vec<Place> {
    let common = radius(peers.len(), width, height);
    // From the smallest identity to the greatest, so that the order they came in doesn't matter.
    let mut order: Vec<usize> = (0..peers.len()).collect();
    order.sort_by_key(|&at| peers[at].0);
    let you = you(width, height);
    let bottom = height - SHORE;
    let middle = Spot::new(width / 2., TOP + (height * 0.70 - TOP) * 0.46);

    // With few, everyone stays nearer the middle: one pad in a far corner would look lost.
    let spread = match peers.len() {
        0 | 1 => 0.22,
        2 => 0.62,
        3 => 0.80,
        _ => 0.95,
    };
    let half = Spot::new(
        ((width / 2. - SIDE - common) * spread).min(common * 5.2),
        ((height * 0.70 - TOP) / 2. - common).max(20.) * spread,
    );
    let mut floating: Vec<(Place, Spot)> = order
        .iter()
        .map(|&at| {
            let (id, size) = peers[at];
            let part = |byte: usize| f32::from(id.0[byte]) / 127.5 - 1.;
            let home = Spot::new(middle.x + part(3) * half.x, middle.y + part(17) * half.y);
            // The far identity bytes part two that would start on the very same spot.
            let start = Spot::new(home.x + part(5) * 3., home.y + part(23) * 3.);
            let radius = common * size;
            (
                Place {
                    spot: start,
                    radius,
                },
                home,
            )
        })
        .collect();

    // Where there is room enough, a strip over your own pad stays free for words.
    let calm = you.spot.y - you.radius - WORDS;
    let taken = peers.len() as f32 * (common * 2. + GAP).powi(2);
    let bottom = if taken < (width - 2. * SIDE) * (calm - TOP) * 0.66 {
        calm
    } else {
        bottom
    };
    let area = (width - 2. * SIDE) * (bottom - TOP);
    let airy = (area / peers.len().max(1) as f32).sqrt() * 0.98;
    const DRIFT: usize = 260;
    const SETTLE: usize = 900;
    for round in 0..DRIFT + SETTLE {
        let settling = round >= DRIFT;
        if !settling {
            let mean =
                floating.iter().map(|(p, _)| p.spot.x).sum::<f32>() / floating.len().max(1) as f32;
            for (place, home) in &mut floating {
                place.spot = place.spot.toward(*home, 0.012);
                place.spot.x += (width / 2. - mean) * 0.05;
            }
        }
        let mut moved = false;
        for a in 0..floating.len() {
            for b in a + 1..floating.len() {
                let (one, two) = (floating[a].0, floating[b].0);
                let near = one.radius + two.radius + GAP;
                // While they drift they keep more distance than they need. Then only what must be.
                let wish = if settling { near } else { near.max(airy) };
                let apart = one.spot.distance(two.spot);
                if apart >= wish {
                    continue;
                }
                let (dx, dy) = if apart > 0.01 {
                    (
                        (two.spot.x - one.spot.x) / apart,
                        (two.spot.y - one.spot.y) / apart,
                    )
                } else {
                    (1., 0.)
                };
                let firm = if settling || apart < near { 0.5 } else { 0.10 };
                let push = (wish - apart) * firm + if settling { 0.05 } else { 0. };
                floating[a].0.spot.x -= dx * push;
                floating[a].0.spot.y -= dy * push;
                floating[b].0.spot.x += dx * push;
                floating[b].0.spot.y += dy * push;
                moved = true;
            }
        }
        for (place, _) in &mut floating {
            let before = place.spot;
            let r = place.radius;
            let away = place.spot.distance(you.spot);
            let clear = r + you.radius + GAP * 1.6;
            if away < clear {
                let part = clear / away.max(1.);
                place.spot = you.spot.toward(place.spot, part);
            }
            place.spot.x = place
                .spot
                .x
                .clamp(SIDE + r, (width - SIDE - r).max(SIDE + r));
            place.spot.y = place.spot.y.clamp(TOP + r, (bottom - r).max(TOP + r));
            moved |= before != place.spot;
        }
        if settling && !moved {
            break;
        }
    }

    let mut places = vec![you; peers.len()];
    for (slot, (place, _)) in order.into_iter().zip(floating) {
        places[slot] = place;
    }
    places
}

/// Who gets what is held over `at`: the nearest pad within reach. With one other device the whole
/// pond is that target.
pub fn target(at: Spot, places: &[(PeerId, Place)]) -> Option<PeerId> {
    /// How far beyond its rim a pad reaches, in logical pixels.
    const REACH: f32 = 74.;
    if let [(only, _)] = places {
        return Some(*only);
    }
    places
        .iter()
        .map(|(id, place)| (*id, place.spot.distance(at) - place.radius))
        .filter(|(_, away)| *away < REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// Half of the room that a sheet lying on the water takes, with a little water around it.
const LIES: (f32, f32) = (32., 37.);

/// The spot nearest to `wanted` where a sheet covers nothing: not the slip with words, which is
/// `slip` wide and high over your own pad, nobody's pad, and no edge. Where everything is taken it
/// stays where it was wanted.
pub fn clear(
    wanted: Spot,
    slip: (Spot, f32, f32),
    pads: &[Place],
    width: f32,
    height: f32,
) -> Spot {
    const STEP: f32 = 10.;
    let is_clear = |spot: Spot| {
        let (middle, wide, high) = slip;
        let beside = (spot.x - middle.x).abs() >= wide / 2. + LIES.0
            || (spot.y - middle.y).abs() >= high / 2. + LIES.1;
        beside
            && pads
                .iter()
                .all(|pad| spot.distance(pad.spot) >= pad.radius + LIES.0)
    };
    let inside = |x: f32, y: f32| {
        Spot::new(
            x.clamp(LIES.0, (width - LIES.0).max(LIES.0)),
            y.clamp(TOP + LIES.1, (height - LIES.1).max(TOP + LIES.1)),
        )
    };
    let wanted = inside(wanted.x, wanted.y);
    if is_clear(wanted) {
        return wanted;
    }
    let (columns, rows) = ((width / STEP) as usize, (height / STEP) as usize);
    // The very column first: straight up from the words is where one looks.
    (0..rows)
        .map(|row| inside(wanted.x, row as f32 * STEP))
        .chain(
            (0..rows * columns)
                .map(|at| inside((at % columns) as f32 * STEP, (at / columns) as f32 * STEP)),
        )
        .filter(|spot| is_clear(*spot))
        .min_by(|a, b| wanted.distance(*a).total_cmp(&wanted.distance(*b)))
        .unwrap_or(wanted)
}

/// Whether words of this size around `middle` lie on open water.
pub fn is_open(middle: Spot, wide: f32, high: f32, pads: &[Place]) -> bool {
    pads.iter().all(|pad| {
        let near = Spot::new(
            pad.spot.x.clamp(middle.x - wide / 2., middle.x + wide / 2.),
            pad.spot.y.clamp(middle.y - high / 2., middle.y + high / 2.),
        );
        near.distance(pad.spot) > pad.radius
    })
}

/// The middle of the strip over your own pad that stays free for words where there is room.
pub fn words_over_you(width: f32, height: f32) -> Spot {
    let you = you(width, height);
    Spot::new(width / 2., you.spot.y - you.radius - WORDS * 0.5)
}

/// The pad to go to from `from` with an arrow key, among `others`: near, and in that direction.
pub fn beside(from: Spot, others: &[(PeerId, Spot)], dx: f32, dy: f32) -> Option<PeerId> {
    others
        .iter()
        .filter_map(|(id, spot)| {
            let (x, y) = (spot.x - from.x, spot.y - from.y);
            let along = x * dx + y * dy;
            let across = (x * dy - y * dx).abs();
            (along > 1. && across < along * 2.5).then_some((*id, along + across * 1.6))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [(f32, f32); 6] = [
        (520., 440.),
        (520., 900.),
        (860., 600.),
        (1400., 440.),
        (1400., 900.),
        (2200., 1300.),
    ];

    fn crowd(peers: usize, salt: u32) -> Vec<(PeerId, f32)> {
        (0..peers as u32)
            .map(|n| {
                let mut state =
                    n.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B) ^ 0x5bd1;
                let id = std::array::from_fn(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    (state >> 9) as u8
                });
                (PeerId(id), 0.94 + 0.12 * f32::from(id[9]) / 255.)
            })
            .collect()
    }

    #[test]
    fn nobody_overlaps_from_one_to_twelve_at_every_size() {
        for (width, height) in SIZES {
            for peers in 1..=12 {
                for salt in 0..24 {
                    let crowd = crowd(peers, salt);
                    let places = places(&crowd, width, height);
                    let you = you(width, height);
                    let at = || format!("{peers} at {width}x{height}, crowd {salt}");
                    for (index, one) in places.iter().enumerate() {
                        let (spot, r) = (one.spot, one.radius);
                        assert!(spot.x - r >= SIDE - 0.5, "{}", at());
                        assert!(spot.x + r <= width - SIDE + 0.5, "{}", at());
                        assert!(spot.y - r >= TOP - 0.5, "{}", at());
                        assert!(spot.y + r <= height - SHORE + 0.5, "{}", at());
                        assert!(spot.distance(you.spot) > r + you.radius + 4., "{}", at());
                        for two in &places[index + 1..] {
                            let gap = spot.distance(two.spot) - r - two.radius;
                            assert!(gap > GAP - 4., "{gap} between {}", at());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_place_depends_on_who_is_here_and_not_on_who_came_first() {
        let mut crowd = crowd(7, 3);
        let before = places(&crowd, 860., 600.);
        crowd.reverse();
        let mut after = places(&crowd, 860., 600.);
        after.reverse();
        assert_eq!(before, after);
    }

    #[test]
    fn one_pad_alone_is_near_the_middle() {
        for salt in 0..40 {
            let place = places(&crowd(1, salt), 860., 600.)[0];
            assert!((place.spot.x - 430.).abs() < 100.);
            assert!((place.spot.y - 210.).abs() < 60.);
        }
    }

    #[test]
    fn the_nearest_pad_in_reach_takes_it_and_a_lonely_one_always() {
        let place = |x, y| Place {
            spot: Spot::new(x, y),
            radius: 60.,
        };
        let (a, b) = (PeerId([1; 32]), PeerId([2; 32]));
        let two = [(a, place(200., 200.)), (b, place(420., 200.))];
        assert_eq!(target(Spot::new(200., 200.), &two), Some(a));
        assert_eq!(target(Spot::new(300., 200.), &two), Some(a));
        assert_eq!(target(Spot::new(320., 200.), &two), Some(b));
        assert_eq!(target(Spot::new(310., 520.), &two), None);
        // Seen red: without its own rule, one pad reaches no further than each of two.
        assert_eq!(target(Spot::new(800., 590.), &two[..1]), Some(a));
        assert_eq!(target(Spot::new(1., 1.), &[]), None);
    }

    #[test]
    fn a_sheet_that_waits_finds_open_water_near_where_it_fell() {
        for (width, height) in SIZES {
            for peers in 1..=5 {
                let pads = places(&crowd(peers, 5), width, height);
                let you = you(width, height);
                let slip = (
                    Spot::new(width / 2., you.spot.y - you.radius - 40.),
                    360.,
                    56.,
                );
                let mut taken = pads.clone();
                taken.push(you);
                for fell in [
                    slip.0,
                    Spot::new(3., 3.),
                    Spot::new(width * 0.3, height * 0.6),
                ] {
                    let at = clear(fell, slip, &taken, width, height);
                    let beside = (at.x - slip.0.x).abs() >= 180. + 25.
                        || (at.y - slip.0.y).abs() >= 28. + 30.;
                    assert!(beside, "{peers} at {width}x{height}: {at:?}");
                    for pad in &taken {
                        assert!(at.distance(pad.spot) > pad.radius + 20., "{at:?}, {pad:?}");
                    }
                }
            }
        }
        // Where nothing is in the way it stays where it fell.
        let slip = (Spot::new(430., 430.), 360., 56.);
        let fell = Spot::new(100., 430.);
        assert_eq!(clear(fell, slip, &[], 860., 600.), fell);
    }

    #[test]
    fn arrows_go_to_the_pad_that_lies_there() {
        let id = |n| PeerId([n; 32]);
        let others = [
            (id(1), Spot::new(100., 100.)),
            (id(2), Spot::new(300., 110.)),
            (id(3), Spot::new(210., 300.)),
        ];
        let from = Spot::new(200., 100.);
        assert_eq!(beside(from, &others, 1., 0.), Some(id(2)));
        assert_eq!(beside(from, &others, -1., 0.), Some(id(1)));
        assert_eq!(beside(from, &others, 0., 1.), Some(id(3)));
        assert_eq!(beside(from, &others, 0., -1.), None);
    }
}

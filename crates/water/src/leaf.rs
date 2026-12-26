use crate::light::{Mood, noise, smooth};
use crate::sim::Water;

/// What makes one lily pad different from the next. The same seed always grows the same leaf.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Where the notch points, in radians clockwise from the right.
    pub turn: f32,
    /// Its size against the others, around 1.
    pub size: f32,
    /// From 0, a cool deep green, to 1, a warm yellow one.
    warm: f32,
    /// Half the width of the notch at the rim, in radii.
    gape: f32,
    veins: f32,
    seed: f32,
}

impl Look {
    pub fn of(seed: &[u8]) -> Self {
        // FNV-1a, once a trait, so that traits are independent of each other.
        let part = |salt: u8| {
            let hash = seed.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b ^ salt)).wrapping_mul(0x0100_0000_01b3)
            });
            ((hash ^ (hash >> 29)) % 4096) as f32 / 4095.
        };
        // The notch opens up or down, never sideways through the name that stands on the leaf.
        let side = if part(7) < 0.5 { 90. } else { 270. };
        Self {
            turn: (side + 100. * (part(1) - 0.5)).to_radians(),
            size: 0.94 + 0.12 * part(2),
            warm: part(3),
            gape: 0.10 + 0.07 * part(4),
            veins: 15. + (part(5) * 4.).floor(),
            seed: part(6) * 97.,
        }
    }

    /// The same leaf with its notch pointing elsewhere.
    pub fn turned(self, turn: f32) -> Self {
        Self { turn, ..self }
    }

    /// How far inside the rim a spot is, in radii: negative outside. `(x, y)` is in radii from the
    /// middle.
    pub fn inside(&self, x: f32, y: f32) -> f32 {
        let (sin, cos) = self.turn.sin_cos();
        let (qx, qy) = (x * cos + y * sin, y * cos - x * sin);
        let around = qy.atan2(qx);
        let rim = 0.965
            + 0.014 * (2. * around + self.seed).cos()
            + 0.009 * (3. * around + self.seed * 1.7).cos()
            + 0.004 * (7. * around + self.seed * 2.3).cos();
        let outer = rim - (qx * qx + qy * qy).sqrt();
        // The notch is a narrow wedge from just beside the stem, with lips that curve away.
        let along = qx - STEM;
        let across = qy.abs();
        let notch = if along > 0. {
            (across - self.gape * along.powf(1.35)) * 0.985
        } else {
            (along * along + across * across).sqrt()
        };
        // Where rim and notch meet the corner is round.
        const ROUND: f32 = 0.13;
        let mix = (0.5 + 0.5 * (notch - outer) / ROUND).clamp(0., 1.);
        notch + (outer - notch) * mix - ROUND * mix * (1. - mix)
    }
}

/// Where the stem holds the leaf, in radii from its middle towards the notch. The notch ends here,
/// so that the middle stays whole under the words that stand on it.
const STEM: f32 = 0.34;
/// Room around the leaf in its picture for the edge to be soft and to shift with the water.
const MARGIN: f32 = 5.;

/// Greens of a leaf, from its middle to its rim.
struct Greens {
    middle: [[f32; 3]; 2],
    rim: [[f32; 3]; 2],
    vein: [f32; 3],
    sheen: [f32; 3],
    /// How strongly the sky lies on the wax.
    gloss: f32,
    /// How much light and shade the leaf's form has.
    relief: f32,
}

const DAY: Greens = Greens {
    middle: [[0.600, 0.810, 0.485], [0.725, 0.860, 0.480]],
    rim: [[0.415, 0.700, 0.400], [0.555, 0.750, 0.365]],
    vein: [0.870, 0.945, 0.700],
    sheen: [0.970, 1.0, 0.930],
    gloss: 0.24,
    relief: 0.135,
};

const NIGHT: Greens = Greens {
    middle: [[0.140, 0.312, 0.220], [0.196, 0.330, 0.192]],
    rim: [[0.105, 0.255, 0.200], [0.155, 0.275, 0.170]],
    vein: [0.330, 0.500, 0.350],
    sheen: [0.560, 0.780, 0.780],
    gloss: 0.12,
    relief: 0.15,
};

/// A lily pad, shaded once and then only bent by the water under it.
pub struct Leaf {
    side: usize,
    scale: f32,
    /// Straight, not premultiplied: red, green, blue and how much of the pixel the leaf covers.
    still: Vec<[f32; 4]>,
    /// The same as it is drawn on still water, in BGRA.
    flat: Vec<u8>,
}

fn byte(v: f32) -> u8 {
    (v * 255. + 0.5).clamp(0., 255.) as u8
}

impl Leaf {
    /// A leaf of `radius` logical pixels, drawn with `scale` pixels each.
    pub fn new(look: Look, radius: f32, scale: f32, mood: Mood) -> Self {
        let side = ((radius + MARGIN) * 2. * scale).ceil() as usize;
        let middle = side as f32 / 2.;
        let greens = match mood {
            Mood::Day => &DAY,
            Mood::Night => &NIGHT,
        };
        let mut still = Vec::with_capacity(side * side);
        for row in 0..side {
            for column in 0..side {
                let x = (column as f32 + 0.5 - middle) / scale / radius;
                let y = (row as f32 + 0.5 - middle) / scale / radius;
                still.push(shade(&look, greens, x, y, radius, scale));
            }
        }
        let flat = still
            .iter()
            .flat_map(|[r, g, b, a]| [*b, *g, *r, *a].map(byte))
            .collect();
        Self {
            side,
            scale,
            still,
            flat,
        }
    }

    /// Pixels a side of its picture.
    pub fn side(&self) -> usize {
        self.side
    }

    /// How wide its picture is, in logical pixels.
    pub fn width(&self) -> f32 {
        self.side as f32 / self.scale
    }

    /// Draws the leaf, afloat with its middle at `(x, y)`, as BGRA with straight alpha.
    pub fn draw(&self, water: &Water, x: f32, y: f32, pixels: &mut Vec<u8>) {
        /// How far a slope moves what is seen of the leaf, and how much it lights it.
        const BEND: f32 = 15.;
        const LIT: f32 = 0.6;
        /// The leaf is stiffer than the water: it follows it only at knots this far apart, in
        /// logical pixels, and runs straight between them.
        const KNOT: f32 = 9.;

        /// A slope below this bends nothing by a visible step.
        const UNSEEN: f32 = 0.009;

        pixels.clear();
        pixels.extend_from_slice(&self.flat);
        if water.is_still() {
            return;
        }
        let side = self.side;
        let step = (KNOT * self.scale) as usize;
        let half = side as f32 / 2.;
        let knots = side.div_ceil(step) + 1;
        let at = |i: usize| ((i * step) as f32 - half) / self.scale;
        // Your own pad reaches below the edge, where nobody sees it.
        let rows = (0..knots - 1).take_while(|row| y + at(*row) < water.foot());
        let slopes: Vec<(f32, f32)> = (0..knots * knots)
            .map(|knot| water.slope(x + at(knot % knots), y + at(knot / knots)))
            .collect();
        let bend = BEND * self.scale;
        for row in rows {
            for column in 0..knots - 1 {
                let knot = row * knots + column;
                let (a, b) = (slopes[knot], slopes[knot + 1]);
                let (c, d) = (slopes[knot + knots], slopes[knot + knots + 1]);
                let still = |slope: (f32, f32)| slope.0.abs() + slope.1.abs() < UNSEEN;
                if [a, b, c, d].into_iter().all(still) {
                    continue;
                }
                let mix = |a: f32, b: f32, part: f32| a + (b - a) * part;
                for v in row * step..((row + 1) * step).min(side) {
                    let down = (v - row * step) as f32 / step as f32;
                    let left = (mix(a.0, c.0, down), mix(a.1, c.1, down));
                    let right = (mix(b.0, d.0, down), mix(b.1, d.1, down));
                    for u in column * step..((column + 1) * step).min(side) {
                        let across = (u - column * step) as f32 / step as f32;
                        let sx = mix(left.0, right.0, across);
                        let sy = mix(left.1, right.1, across);
                        let [r, g, b, a] = self.look(u as f32 + sx * bend, v as f32 + sy * bend);
                        let pixel = &mut pixels[(v * side + u) * 4..][..4];
                        if a <= 0. {
                            pixel[3] = 0;
                            continue;
                        }
                        let lit = (-(sx * 0.55 + sy * 0.83) * LIT).clamp(-0.25, 0.4);
                        let tone = |v: f32| {
                            if lit > 0. {
                                v + (1. - v) * lit * 0.8
                            } else {
                                v * (1. + lit)
                            }
                        };
                        pixel.copy_from_slice(&[tone(b), tone(g), tone(r), a].map(byte));
                    }
                }
            }
        }
    }

    fn look(&self, u: f32, v: f32) -> [f32; 4] {
        let most = self.side as f32 - 1.001;
        let (u, v) = (u.clamp(0., most), v.clamp(0., most));
        let (c, r) = (u as usize, v as usize);
        let (fu, fv) = (u - c as f32, v - r as f32);
        let at = r * self.side + c;
        let (a, b) = (self.still[at], self.still[at + 1]);
        let below = (at + self.side).min(self.still.len() - 2);
        let (d, e) = (self.still[below], self.still[below + 1]);
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fu;
            top + (d[i] + (e[i] - d[i]) * fu - top) * fv
        })
    }
}

/// One spot of a leaf in still water, at `(x, y)` radii from its middle.
fn shade(look: &Look, greens: &Greens, x: f32, y: f32, radius: f32, scale: f32) -> [f32; 4] {
    let inside = look.inside(x, y);
    let edge = inside * radius;
    let cover = (edge * scale + 0.5).clamp(0., 1.);

    let (sin, cos) = look.turn.sin_cos();
    let (qx, qy) = (x * cos + y * sin, y * cos - x * sin);
    let far = (qx * qx + qy * qy).sqrt();
    let (ox, oy) = if far > 0.001 {
        (x / far, y / far)
    } else {
        (0., 0.)
    };
    // How much a surface leaning this way sees the light, which is low in the upper left.
    let sees = |nx: f32, ny: f32| -(nx * 0.55 + ny * 0.83);

    // Veins fan out from the stem, a little unevenly, and fork before the rim.
    let (vx, vy) = (qx - STEM, qy);
    let out = (vx * vx + vy * vy).sqrt();
    let turn = vy.atan2(vx) / std::f32::consts::TAU + 0.5;
    let sway = 0.35 * noise(out * 2.2 + look.seed, turn * look.veins * 0.5) - 0.17;
    let phase = turn * look.veins + sway + 0.5;
    let beside = phase - phase.floor() - 0.5;
    let wide = std::f32::consts::TAU / look.veins * out;
    let mut off = beside.abs() * wide;
    if out > 0.56 {
        off = off.min((off - (out - 0.56) * 0.24).abs());
    }
    let thick = 0.011 * (1. - 0.72 * far.min(1.)) + 0.6 / radius / scale;
    let vein = (-(off / thick).powi(2)).exp()
        * smooth((out / 0.10).clamp(0., 1.))
        * (1. - smooth(((far - 0.80) / 0.17).clamp(0., 1.)));

    // The blade swells a little between its veins, and its rim turns up.
    let swell = (beside * std::f32::consts::TAU).sin()
        * smooth(((out - 0.12) / 0.4).clamp(0., 1.))
        * (1. - smooth(((far - 0.82) / 0.16).clamp(0., 1.)));
    let (tx, ty) = (-oy, ox);
    let curl = smooth((1. - inside / 0.17).clamp(0., 1.));
    let form =
        sees(tx, ty) * swell * 0.34 + sees(-ox, -oy) * curl * 0.95 - (x * 0.55 + y * 0.83) * 0.22;

    let warm = look.warm;
    let old =
        noise(x * 3.1 + look.seed, y * 3.1) * 0.6 + noise(x * 9. + 3., y * 9. + look.seed) * 0.4;
    let toward = (far * far * 0.85 + (old - 0.5) * 0.42).clamp(0., 1.);
    // The sky lies softly on the wax, up towards the light.
    let sky = (-((x + 0.34).powi(2) * 1.6 + (y + 0.44).powi(2) * 3.2) * 1.9).exp();
    let sky = sky * greens.gloss * (0.85 + 0.35 * swell) * (1. - curl * 0.6);
    // A thin line of light where the lip faces it, and a dark one where it turns away.
    let lip = (-((edge - 0.9) / 0.85).powi(2)).exp();
    let facing = sees(ox, oy);
    let lip_light = lip * facing.max(0.) * 0.55;
    let lip_shade = lip * (-facing).max(0.) * 0.30;

    let color: [f32; 3] = std::array::from_fn(|i| {
        let blend = |pair: &[[f32; 3]; 2]| pair[0][i] + (pair[1][i] - pair[0][i]) * warm;
        let (middle, rim) = (blend(&greens.middle), blend(&greens.rim));
        let mut v = middle + (rim - middle) * toward;
        v += (greens.vein[i] - v) * vein * 0.30;
        v *= 1. + form * greens.relief * 1.5;
        v += (greens.sheen[i] - v) * (sky + lip_light);
        v * (1. - lip_shade)
    });
    if cover > 0. {
        return [color[0], color[1], color[2], cover];
    }
    [color[0], color[1], color[2], 0.]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_always_grows_the_same_leaf_and_others_differ() {
        let one = Look::of(&[7; 32]);
        assert_eq!(one, Look::of(&[7; 32]));
        assert_ne!(one, Look::of(&[8; 32]));
    }

    #[test]
    fn every_leaf_has_a_whole_middle_and_a_notch_that_opens_to_the_rim() {
        for seed in 0..64u8 {
            let look = Look::of(&[seed; 32]);
            for around in 0..24 {
                let (sin, cos) = (around as f32 / 24. * std::f32::consts::TAU).sin_cos();
                assert!(look.inside(cos * 1.02, sin * 1.02) < 0., "fits its radius");
                assert!(
                    look.inside(
                        cos * 0.05 - look.turn.cos() * 0.1,
                        sin * 0.05 - look.turn.sin() * 0.1
                    ) > 0.
                );
            }
            let (sin, cos) = look.turn.sin_cos();
            assert!(
                look.inside(cos * 0.8, sin * 0.8) < 0.,
                "open where it points"
            );
            // Seen red: the notch nearly at the middle, through what stands there.
            assert!(look.inside(cos * 0.3, sin * 0.3) > 0., "whole under words");
        }
    }

    #[test]
    fn still_water_leaves_the_leaf_as_it_grew_and_a_wave_bends_it() {
        let leaf = Leaf::new(Look::of(&[3; 32]), 40., 1., Mood::Day);
        let mut water = Water::new(300., 200.);
        let (mut flat, mut bent) = (Vec::new(), Vec::new());
        leaf.draw(&water, 150., 100., &mut flat);
        assert_eq!(flat.len(), leaf.side() * leaf.side() * 4);
        water.drop(150., 60., 9., 0.5);
        for _ in 0..20 {
            water.advance(1. / 60.);
        }
        leaf.draw(&water, 150., 100., &mut bent);
        assert_ne!(flat, bent);
    }
}

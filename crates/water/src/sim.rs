/// The width of a cell, in logical pixels.
pub const CELL: f32 = 3.;
/// How fast a wave runs, in logical pixels a second.
pub const SPEED: f32 = 210.;
/// Steps a second. The scheme is stable while `SPEED / RATE / CELL` is below 0.7.
const RATE: f32 = 120.;
/// How much of a wave is left after a second.
const KEEPS: f32 = 0.30;
/// Cells at the shore over which waves die instead of bouncing back.
const SHORE: usize = 14;
/// Below this height (in any cell) the pond counts as still.
const STILL: f32 = 0.0035;

/// How often a drop makes the surface bob, in times a second: the distance between its rings.
const BOB: f32 = 6.2;
/// How long a drop's bobbing takes to die down, in seconds.
const BOB_DIES: f32 = 0.17;

/// Something fell in, and the surface still bobs there.
struct Drop {
    x: f32,
    y: f32,
    radius: f32,
    strength: f32,
    age: f32,
}

/// A height field with waves on it. Lengths are logical pixels.
pub struct Water {
    pub(crate) columns: usize,
    pub(crate) rows: usize,
    pub(crate) now: Vec<f32>,
    before: Vec<f32>,
    next: Vec<f32>,
    keep: Vec<f32>,
    drops: Vec<Drop>,
    owed: f32,
    still: bool,
}

impl Water {
    pub fn new(width: f32, height: f32) -> Self {
        let columns = (width / CELL).ceil().max(8.) as usize + 3;
        let rows = (height / CELL).ceil().max(8.) as usize + 3;
        let cells = columns * rows;
        let keep_a_step = KEEPS.powf(1. / RATE);
        let mut keep = vec![keep_a_step; cells];
        for row in 0..rows {
            for column in 0..columns {
                let edge = column
                    .min(row)
                    .min(columns - 1 - column)
                    .min(rows - 1 - row);
                if edge < SHORE {
                    let part = 1. - edge as f32 / SHORE as f32;
                    keep[row * columns + column] = keep_a_step * (1. - 0.16 * part * part);
                }
            }
        }
        Self {
            columns,
            rows,
            now: vec![0.; cells],
            before: vec![0.; cells],
            next: vec![0.; cells],
            keep,
            drops: Vec::new(),
            owed: 0.,
            still: true,
        }
    }

    /// Whether nothing moves. A still pond needs no more frames.
    pub fn is_still(&self) -> bool {
        self.still
    }

    /// Lets something fall in: a train of rings runs out from there.
    pub fn drop(&mut self, x: f32, y: f32, radius: f32, strength: f32) {
        self.drops.push(Drop {
            x,
            y,
            radius,
            strength,
            age: 0.,
        });
        self.still = false;
    }

    /// Pushes the surface down by `depth` at a spot about `radius` wide, and up around it, so that
    /// the pond holds as much water as before. A negative depth lifts it.
    pub fn press(&mut self, x: f32, y: f32, radius: f32, depth: f32) {
        let (cx, cy) = (x / CELL + 1., y / CELL + 1.);
        let r = (radius / CELL).max(2.2);
        let reach = (r * 2.6).ceil() as isize;
        for row in
            (cy as isize - reach).max(1)..(cy as isize + reach + 1).min(self.rows as isize - 1)
        {
            for column in (cx as isize - reach).max(1)
                ..(cx as isize + reach + 1).min(self.columns as isize - 1)
            {
                let (dx, dy) = (column as f32 - cx, row as f32 - cy);
                let far = (dx * dx + dy * dy) / (r * r);
                let push = depth * (1. - far) * (-far).exp();
                self.now[row as usize * self.columns + column as usize] -= push;
            }
        }
        self.still = false;
    }

    /// How far down the pond reaches.
    pub(crate) fn foot(&self) -> f32 {
        (self.rows - 3) as f32 * CELL
    }

    /// How high the surface stands at a spot, against still water.
    pub fn height(&self, x: f32, y: f32) -> f32 {
        self.between(x, y, |at| self.now[at])
    }

    /// Which way the surface leans at a spot, to the right and downwards: what floats there leans
    /// with it.
    pub fn slope(&self, x: f32, y: f32) -> (f32, f32) {
        let (n, w) = (&self.now, self.columns);
        (
            self.between(x, y, |at| n[at + 1] - n[at - 1]),
            self.between(x, y, |at| n[at + w] - n[at - w]),
        )
    }

    /// A value of the cells, between the four that surround a spot.
    fn between(&self, x: f32, y: f32, of: impl Fn(usize) -> f32) -> f32 {
        let gx = (x / CELL + 1.).clamp(1., self.columns as f32 - 2.01);
        let gy = (y / CELL + 1.).clamp(1., self.rows as f32 - 2.01);
        let (column, row) = (gx as usize, gy as usize);
        let (column, row) = (column.min(self.columns - 3), row.min(self.rows - 3));
        let (fx, fy) = (gx - column as f32, gy - row as f32);
        let at = row * self.columns + column;
        let top = of(at) + (of(at + 1) - of(at)) * fx;
        let below = at + self.columns;
        let bottom = of(below) + (of(below + 1) - of(below)) * fx;
        top + (bottom - top) * fy
    }

    /// Lets `seconds` pass.
    pub fn advance(&mut self, seconds: f32) {
        if self.still {
            return;
        }
        // A window that was hidden doesn't owe its waves a rush.
        self.owed = (self.owed + seconds).min(0.05);
        while self.owed >= 1. / RATE {
            self.owed -= 1. / RATE;
            self.bob();
            self.step();
        }
    }

    fn bob(&mut self) {
        let mut drops = std::mem::take(&mut self.drops);
        drops.retain_mut(|drop| {
            let swing =
                (drop.age * BOB * std::f32::consts::TAU).cos() * (-drop.age / BOB_DIES).exp();
            self.press(
                drop.x,
                drop.y,
                drop.radius,
                drop.strength * swing * 60. / RATE,
            );
            drop.age += 1. / RATE;
            drop.age < BOB_DIES * 4.
        });
        self.drops = drops;
    }

    fn step(&mut self) {
        let pull = (SPEED / RATE / CELL).powi(2);
        let w = self.columns;
        let mut highest = 0f32;
        for row in 1..self.rows - 1 {
            let at = row * w;
            let (up, here, down) = (
                &self.now[at - w..at],
                &self.now[at..at + w],
                &self.now[at + w..at + 2 * w],
            );
            let before = &self.before[at..at + w];
            let keep = &self.keep[at..at + w];
            let next = &mut self.next[at..at + w];
            for c in 1..w - 1 {
                // Nine points, so that rings are round.
                let near = up[c] + down[c] + here[c - 1] + here[c + 1];
                let far = up[c - 1] + up[c + 1] + down[c - 1] + down[c + 1];
                let bend = (4. * near + far - 20. * here[c]) / 6.;
                let value = here[c] + (here[c] - before[c]) * keep[c] + pull * bend;
                next[c] = value * (0.9985 + 0.0015 * keep[c]);
            }
            for value in &next[1..w - 1] {
                highest = highest.max(value.abs());
            }
        }
        std::mem::swap(&mut self.before, &mut self.now);
        std::mem::swap(&mut self.now, &mut self.next);
        if highest < STILL && self.drops.is_empty() {
            self.now.fill(0.);
            self.before.fill(0.);
            self.still = true;
            self.owed = 0.;
        }
    }
}

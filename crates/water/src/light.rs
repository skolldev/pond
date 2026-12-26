use crate::shadow::Shadow;
use crate::sim::{CELL, Water};

/// The time of day over the pond.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Day,
    Night,
}

struct Palette {
    far: [f32; 3],
    near: [f32; 3],
    cloud: [f32; 3],
    shade: [f32; 3],
    glint: [f32; 3],
    clouds: f32,
    /// How bright a slope towards the light gets, and how much a crest glitters. By night both are
    /// held back, so that pale words can still be read over a wave.
    bright: f32,
    shine: f32,
    /// How much of the light a shadow takes.
    shadow: f32,
}

const DAY: Palette = Palette {
    far: [0.640, 0.885, 0.795],
    near: [0.150, 0.640, 0.545],
    cloud: [0.945, 0.985, 0.945],
    shade: [0.030, 0.460, 0.420],
    glint: [1.0, 1.0, 0.96],
    clouds: 0.36,
    bright: 0.33,
    shine: 0.80,
    shadow: 0.55,
};

const NIGHT: Palette = Palette {
    far: [0.070, 0.190, 0.235],
    near: [0.018, 0.070, 0.100],
    cloud: [0.150, 0.330, 0.370],
    shade: [0.005, 0.030, 0.048],
    glint: [0.72, 0.93, 0.92],
    clouds: 0.36,
    bright: 0.16,
    shine: 0.17,
    shadow: 0.80,
};

/// The sky that the pond mirrors is kept at this many logical pixels a texel: it is soft anyway.
const TEXEL: f32 = 4.;
/// How far beyond the window the sky goes on, for slopes that look past the edge.
const BEYOND: f32 = 96.;

/// Shades a [`Water`] into pixels.
pub struct Light {
    width: usize,
    height: usize,
    /// Pixels a logical pixel.
    scale: f32,
    palette: Palette,
    sky: Vec<[f32; 4]>,
    sky_columns: usize,
    sky_rows: usize,
    /// The still pond with its lasting shadows, and which change of them it shows. Most of the pond
    /// is still most of the time, and is copied from here.
    still: Vec<u8>,
    shows: u64,
}

/// The pond is looked at in squares of this many cells a side for whether anything moves there.
const SQUARE: usize = 8;
/// Below this height a wave changes no pixel by a visible step.
const UNSEEN: f32 = 0.006;

impl Light {
    /// For a pond of `width` by `height` logical pixels, drawn with `scale` pixels each.
    pub fn new(width: f32, height: f32, scale: f32, mood: Mood) -> Self {
        let palette = match mood {
            Mood::Day => DAY,
            Mood::Night => NIGHT,
        };
        let sky_columns = ((width + 2. * BEYOND) / TEXEL).ceil() as usize + 2;
        let sky_rows = ((height + 2. * BEYOND) / TEXEL).ceil() as usize + 2;
        let mut sky = Vec::with_capacity(sky_columns * sky_rows);
        for row in 0..sky_rows {
            for column in 0..sky_columns {
                let x = column as f32 * TEXEL - BEYOND;
                let y = row as f32 * TEXEL - BEYOND;
                sky.push(palette.sky(x, y, height));
            }
        }
        Self {
            width: (width * scale).round().max(1.) as usize,
            height: (height * scale).round().max(1.) as usize,
            scale,
            palette,
            sky,
            sky_columns,
            sky_rows,
            still: Vec::new(),
            shows: 0,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Draws the water, with what lies in `shadow` on it, as BGRA into `pixels`, which is resized to
    /// fit.
    pub fn draw(&mut self, water: &Water, shadow: &Shadow, pixels: &mut Vec<u8>) {
        let bytes = self.width * self.height * 4;
        if self.shows != shadow.change || self.still.len() != bytes {
            let mut still = std::mem::take(&mut self.still);
            still.resize(bytes, 255);
            let flat = Water::new(1., 1.);
            self.in_bands(&mut still, |first, part| {
                self.shade(None, &flat, shadow, first, part)
            });
            self.still = still;
            self.shows = shadow.change;
        }
        pixels.resize(bytes, 255);
        let squares = self.squares(water, shadow);
        self.in_bands(pixels, |first, part| {
            self.shade(Some(&squares), water, shadow, first, part);
        });
    }

    fn in_bands(&self, pixels: &mut [u8], paint: impl Fn(usize, &mut [u8]) + Sync) {
        let threads = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(1, 6);
        let band = self.height.div_ceil(threads);
        let paint = &paint;
        std::thread::scope(|scope| {
            for (index, part) in pixels.chunks_mut(band * self.width * 4).enumerate() {
                scope.spawn(move || paint(index * band, part));
            }
        });
    }

    /// Which squares of the pond something moves in, row by row.
    fn squares(&self, water: &Water, shadow: &Shadow) -> Squares {
        let (columns, rows) = (water.columns.div_ceil(SQUARE), water.rows.div_ceil(SQUARE));
        let mut moves = vec![Square::Still; columns * rows];
        for (at, moves) in moves.iter_mut().enumerate() {
            let (column, row) = (at % columns, at / columns);
            // A slope looks one cell further, and a pixel lies between two.
            let across =
                (column * SQUARE).saturating_sub(2)..((column + 1) * SQUARE + 2).min(water.columns);
            let down = (row * SQUARE).saturating_sub(2)..((row + 1) * SQUARE + 2).min(water.rows);
            let mut waves = down.clone().map(|row| {
                let line = &water.now[row * water.columns..][across.clone()];
                line.iter()
                    .fold(0f32, |most, height| most.max(height.abs()))
            });
            let still = !waves.any(|height| height > UNSEEN)
                && !shadow.passes(across.clone(), down.clone());
            *moves = if still {
                Square::Still
            } else {
                // A wave bends what is seen of a shadow by a few cells.
                let wide = |range: std::ops::Range<usize>, most: usize| {
                    range.start.saturating_sub(7)..(range.end + 7).min(most)
                };
                if shadow.any(wide(across, water.columns), wide(down, water.rows)) {
                    Square::Shaded
                } else {
                    Square::Moves
                }
            };
        }
        Squares { columns, moves }
    }

    /// Shades the rows from `first` on into `part`: only the squares that move, if those are known.
    fn shade(
        &self,
        squares: Option<&Squares>,
        water: &Water,
        shadow: &Shadow,
        first: usize,
        part: &mut [u8],
    ) {
        let side = SQUARE as f32 * CELL * self.scale;
        for (line, pixels) in part.chunks_mut(self.width * 4).enumerate() {
            let row = first + line;
            let Some(squares) = squares else {
                self.line(None, Some(shadow), row, 0, pixels);
                continue;
            };
            let still = &self.still[row * self.width * 4..][..self.width * 4];
            let down = ((row as f32 / self.scale / CELL + 1.) as usize) / SQUARE;
            let moves = &squares.moves[down * squares.columns..][..squares.columns];
            // The first square is a cell short, because the grid starts outside the window.
            let start = |square: usize| {
                let at = square as f32 * side - CELL * self.scale;
                (at.ceil().max(0.) as usize).min(self.width)
            };
            for (square, moves) in moves.iter().enumerate() {
                let (from, to) = (start(square), start(square + 1));
                let bytes = from * 4..to * 4;
                match moves {
                    Square::Still => pixels[bytes.clone()].copy_from_slice(&still[bytes]),
                    Square::Moves => self.line(Some(water), None, row, from, &mut pixels[bytes]),
                    Square::Shaded => {
                        self.line(Some(water), Some(shadow), row, from, &mut pixels[bytes]);
                    }
                }
            }
        }
    }

    /// Shades one row from column `from` on. Without `water` it is still, and nothing passes over it.
    fn line(
        &self,
        water: Option<&Water>,
        shadow: Option<&Shadow>,
        row_of_pixels: usize,
        from: usize,
        pixels: &mut [u8],
    ) {
        let glint = self.palette.glint;
        let s = self.palette.shade;
        let y = row_of_pixels as f32 / self.scale;
        let gy = y / CELL + 1.;
        // The slopes along this row of pixels, once for each column of cells, so that only what lies
        // across is left to do for each pixel.
        const MOST: usize = SQUARE + 4;
        let mut slopes = [(0f32, 0f32); MOST];
        let first_cell = ((from as f32 / self.scale / CELL + 1.) as usize).max(1);
        if let Some(water) = water {
            let w = water.columns;
            let row = (gy as usize).clamp(1, water.rows - 3);
            let fy = gy - row as f32;
            let n = &water.now;
            for (index, slope) in slopes.iter_mut().enumerate() {
                let at = row * w + (first_cell + index).min(w - 2);
                let across = |at: usize| n[at + 1] - n[at - 1];
                let down = |at: usize| n[at + w] - n[at - w];
                let (one, two) = (across(at), across(at + w));
                let (three, four) = (down(at), down(at + w));
                *slope = (one + (two - one) * fy, three + (four - three) * fy);
            }
        }
        for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let column = from + index;
            let x = column as f32 / self.scale;
            let (sx, sy) = if water.is_some() {
                let gx = x / CELL + 1. - first_cell as f32;
                let cell = (gx as usize).min(MOST - 2);
                let part = gx - cell as f32;
                let (a, b) = (slopes[cell], slopes[cell + 1]);
                (a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part)
            } else {
                (0., 0.)
            };
            let [r, g, bl] = self.look(x + sx * 90., y + sy * 150.);
            // Light comes from the upper left, low over the water.
            let lit = -(sx * 0.55 + sy * 0.83);
            let bright = (lit * 1.15).clamp(-0.35, self.palette.bright / 0.55);
            let shine = (lit * 2.4 - 0.22).max(0.);
            let shine = self.palette.shine * shine * shine / (0.12 + shine * shine);
            let tone = |base: f32, shade: f32, glint: f32| {
                let v = if bright >= 0. {
                    base + (glint - base) * bright * 0.55
                } else {
                    base + (shade - base) * -bright * 1.5
                };
                v + (glint - v) * shine
            };
            // A shadow lies under the surface, so a wave bends it too.
            let dark = shadow.map_or(0., |shadow| {
                shadow.at(x + sx * 34., y + sy * 34., water.is_some()) * self.palette.shadow
            });
            // Half a step of noise hides the steps of a long, soft gradient.
            let dither =
                ((column.wrapping_mul(7919) ^ row_of_pixels.wrapping_mul(6101)) % 97) as f32 / 97.
                    - 0.5;
            let byte =
                |v: f32, s: f32| ((v + (s - v) * dark) * 255. + 0.5 + dither).clamp(0., 255.) as u8;
            pixel[0] = byte(tone(bl, s[2], glint[2]), s[2]);
            pixel[1] = byte(tone(g, s[1], glint[1]), s[1]);
            pixel[2] = byte(tone(r, s[0], glint[0]), s[0]);
            pixel[3] = 255;
        }
    }

    /// The sky that is seen at a spot.
    fn look(&self, x: f32, y: f32) -> [f32; 3] {
        let u = ((x + BEYOND) / TEXEL).clamp(0., self.sky_columns as f32 - 2.001);
        let v = ((y + BEYOND) / TEXEL).clamp(0., self.sky_rows as f32 - 2.001);
        let (c, r) = (u as usize, v as usize);
        let (fu, fv) = (u - c as f32, v - r as f32);
        let at = r * self.sky_columns + c;
        let (a, b) = (self.sky[at], self.sky[at + 1]);
        let (d, e) = (
            self.sky[at + self.sky_columns],
            self.sky[at + self.sky_columns + 1],
        );
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fu;
            let bottom = d[i] + (e[i] - d[i]) * fu;
            top + (bottom - top) * fv
        })
    }
}

/// What there is to do for a square of the pond.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Square {
    Still,
    /// It moves, and no shadow is near.
    Moves,
    /// It moves, or a shadow over it does.
    Shaded,
}

struct Squares {
    columns: usize,
    moves: Vec<Square>,
}

impl Palette {
    fn sky(&self, x: f32, y: f32, height: f32) -> [f32; 4] {
        let down = (y / height).clamp(-0.2, 1.2);
        let down = smooth(((down + 0.2) / 1.4).clamp(0., 1.));
        // Each layer lies at its own angle, so that the squares the noise is made of never show.
        let (u, v) = (x / 300., y / 170.);
        let turned = |turn: f32, size: f32, off: f32| {
            let (sin, cos) = turn.sin_cos();
            noise(
                (u * cos - v * sin) * size + off,
                (u * sin + v * cos) * size + off * 1.7,
            )
        };
        let drift = turned(0.5, 0.8, 9.) - 0.5;
        let (u, v) = (u + drift * 1.3, v + drift * 0.7);
        let turned = |turn: f32, size: f32, off: f32| {
            let (sin, cos) = turn.sin_cos();
            noise(
                (u * cos - v * sin) * size + off,
                (u * sin + v * cos) * size + off * 1.7,
            )
        };
        let cloud = turned(0.35, 1., 21.) * 0.52
            + turned(1.1, 1.9, 40.) * 0.27
            + turned(2.0, 3.7, 17.) * 0.14
            + turned(2.9, 7.1, 5.) * 0.07;
        let cloud =
            smooth(((cloud - 0.40) / 0.38).clamp(0., 1.)) * self.clouds * (1. - 0.55 * down);
        let mut color = [0.; 4];
        for i in 0..3 {
            let base = self.far[i] + (self.near[i] - self.far[i]) * down;
            color[i] = base + (self.cloud[i] - base) * cloud;
        }
        color
    }
}

pub(crate) fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

pub(crate) fn noise(x: f32, y: f32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(x - cx), smooth(y - cy));
    let at = |dx: f32, dy: f32| {
        let mut h = ((cx + dx) as i32 as u32).wrapping_mul(0x9E37_79B1)
            ^ ((cy + dy) as i32 as u32).wrapping_mul(0x85EB_CA77);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        h = h.wrapping_mul(0x297A_2D39);
        h ^= h >> 15;
        h as f32 / u32::MAX as f32
    };
    let top = at(0., 0.) + (at(1., 0.) - at(0., 0.)) * fx;
    let bottom = at(0., 1.) + (at(1., 1.) - at(0., 1.)) * fx;
    top + (bottom - top) * fy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_copied_from_the_still_pond_looks_like_what_is_shaded() {
        let (w, h) = (500., 380.);
        let mut water = Water::new(w, h);
        let mut shadow = Shadow::new(w, h);
        shadow.sheet(120., 90., 60., 60., 0.2, 6., 1.);
        shadow.fresh();
        shadow.sheet(380., 300., 40., 50., 0.2, 6., 1.);
        water.drop(250., 190., 9., 0.5);
        let mut copied = Vec::new();
        let mut light = Light::new(w, h, 1., Mood::Day);
        // Seen red: keeping the shadow of what passed while the still pond was shaded.
        light.draw(&water, &shadow, &mut copied);
        shadow.fresh();
        shadow.sheet(150., 300., 40., 50., 0.2, 6., 1.);
        for _ in 0..40 {
            water.advance(1. / 60.);
        }
        light.draw(&water, &shadow, &mut copied);
        let mut shaded = vec![0; copied.len()];
        let everywhere = Squares {
            columns: water.columns.div_ceil(SQUARE),
            moves: vec![
                Square::Shaded;
                water.columns.div_ceil(SQUARE) * water.rows.div_ceil(SQUARE)
            ],
        };
        light.shade(Some(&everywhere), &water, &shadow, 0, &mut shaded);
        let some = light.squares(&water, &shadow).moves;
        assert!(some.contains(&Square::Shaded) && some.contains(&Square::Still));
        // Seen red: `UNSEEN` six times higher.
        for (one, two) in copied.iter().zip(&shaded) {
            assert!(one.abs_diff(*two) <= 2);
        }
    }
}

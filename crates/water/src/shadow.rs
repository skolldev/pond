use crate::leaf::Look;
use crate::light::smooth;
use crate::sim::CELL;

/// Where things keep the light from the water, on the same grid as the waves: a shadow is soft
/// anyway. Lengths are logical pixels.
///
/// What rests on the water long casts a shadow that lasts. What passes over it is cast anew for
/// each frame, after [`Shadow::fresh`].
pub struct Shadow {
    columns: usize,
    rows: usize,
    lasting: Vec<f32>,
    passing: Vec<f32>,
    /// Counts the changes to what lasts, so that a picture of it can be kept.
    pub(crate) change: u64,
    /// Whether anything passes, and else `passing` is all nothing.
    passes: bool,
    casts_passing: bool,
}

impl Shadow {
    pub fn new(width: f32, height: f32) -> Self {
        let columns = (width / CELL).ceil().max(8.) as usize + 3;
        let rows = (height / CELL).ceil().max(8.) as usize + 3;
        Self {
            columns,
            rows,
            lasting: vec![0.; columns * rows],
            passing: vec![0.; columns * rows],
            change: 1,
            passes: false,
            casts_passing: false,
        }
    }

    /// Takes all shadows away. Those cast from here on last.
    pub fn clear(&mut self) {
        self.lasting.fill(0.);
        self.change += 1;
        self.fresh();
        self.casts_passing = false;
    }

    /// Takes away what passed. The shadows cast from here on are for one frame.
    pub fn fresh(&mut self) {
        if self.passes {
            self.passing.fill(0.);
            self.passes = false;
        }
        self.casts_passing = true;
    }

    /// Whether there is any shadow in these cells, lasting or passing.
    pub(crate) fn any(
        &self,
        columns: std::ops::Range<usize>,
        rows: std::ops::Range<usize>,
    ) -> bool {
        self.passes(columns.clone(), rows.clone())
            || rows.into_iter().any(|row| {
                let line = &self.lasting[row * self.columns..][..self.columns];
                line[columns.clone()].iter().any(|dark| *dark > 0.)
            })
    }

    /// Whether something passes over any of these cells.
    pub(crate) fn passes(
        &self,
        columns: std::ops::Range<usize>,
        rows: std::ops::Range<usize>,
    ) -> bool {
        self.passes
            && rows.into_iter().any(|row| {
                let line = &self.passing[row * self.columns..][..self.columns];
                line[columns.clone()].iter().any(|dark| *dark > 0.)
            })
    }

    /// The shadow of a leaf that floats `lift` above the water: the higher, the further away and the
    /// softer.
    pub fn leaf(&mut self, look: &Look, x: f32, y: f32, radius: f32, lift: f32, strength: f32) {
        let soft = 5. + lift * 1.1;
        self.cast(x, y, radius, lift, soft, strength, |dx, dy| {
            look.inside(dx / radius, dy / radius) * radius
        });
    }

    /// The shadow of a sheet of `width` by `height`, turned by `turn` radians.
    #[expect(clippy::too_many_arguments, reason = "a place, a shape and a lift")]
    pub fn sheet(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        turn: f32,
        lift: f32,
        strength: f32,
    ) {
        let (sin, cos) = turn.sin_cos();
        let reach = width.max(height) / 2. * 1.42;
        let soft = 4. + lift * 1.1;
        self.cast(x, y, reach, lift, soft, strength, |dx, dy| {
            let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
            let (ox, oy) = (u.abs() - width / 2., v.abs() - height / 2.);
            -(ox.max(0.).hypot(oy.max(0.)) + ox.max(oy).min(0.))
        });
    }

    #[expect(clippy::too_many_arguments, reason = "only the two above call it")]
    fn cast(
        &mut self,
        x: f32,
        y: f32,
        reach: f32,
        lift: f32,
        soft: f32,
        strength: f32,
        inside: impl Fn(f32, f32) -> f32,
    ) {
        // Away from the light, which comes from the upper left.
        let (x, y) = (x + lift * 0.62, y + lift);
        let far = reach + soft;
        let layer = if self.casts_passing {
            self.passes = true;
            &mut self.passing
        } else {
            self.change += 1;
            &mut self.lasting
        };
        let cell = |v: f32, most: usize| (v / CELL + 1.).clamp(0., most as f32 - 1.) as usize;
        for row in cell(y - far, self.rows)..=cell(y + far, self.rows) {
            let dy = (row as f32 - 1.) * CELL - y;
            for column in cell(x - far, self.columns)..=cell(x + far, self.columns) {
                let dx = (column as f32 - 1.) * CELL - x;
                let part = smooth(((inside(dx, dy) + soft) / (2. * soft)).clamp(0., 1.));
                let dark = &mut layer[row * self.columns + column];
                // Two shadows on one spot are no darker than the darker one.
                *dark = dark.max(part * strength);
            }
        }
    }

    /// How dark it is at a spot, with what passes or with only what lasts.
    pub(crate) fn at(&self, x: f32, y: f32, passing: bool) -> f32 {
        let gx = (x / CELL + 1.).clamp(0., self.columns as f32 - 1.01);
        let gy = (y / CELL + 1.).clamp(0., self.rows as f32 - 1.01);
        let (column, row) = (gx as usize, gy as usize);
        let (fx, fy) = (gx - column as f32, gy - row as f32);
        let at = row * self.columns + column;
        let of = |d: &[f32]| {
            let top = d[at] + (d[at + 1] - d[at]) * fx;
            let below = at + self.columns;
            let bottom = d[below] + (d[below + 1] - d[below]) * fx;
            top + (bottom - top) * fy
        };
        // Two shadows on one spot are no darker than the darker one.
        if passing && self.passes {
            of(&self.lasting).max(of(&self.passing))
        } else {
            of(&self.lasting)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shadow_falls_away_from_the_light_and_ends_nearby() {
        let mut shadow = Shadow::new(400., 300.);
        assert_eq!(shadow.at(200., 150., true), 0.);
        shadow.sheet(200., 150., 40., 50., 0., 6., 1.);
        assert!(shadow.at(200., 150., true) > 0.9);
        assert!(shadow.at(222., 178., true) > shadow.at(178., 122., true));
        assert_eq!(shadow.at(300., 150., true), 0.);
        // What passes comes on top, and leaves what lasts behind.
        shadow.fresh();
        shadow.sheet(300., 150., 40., 50., 0., 6., 1.);
        assert!(shadow.at(300., 150., true) > 0.9);
        shadow.fresh();
        assert_eq!(shadow.at(300., 150., true), 0.);
        assert!(shadow.at(200., 150., true) > 0.9);
        shadow.clear();
        assert_eq!(shadow.at(200., 150., true), 0.);
    }
}

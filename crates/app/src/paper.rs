//! Paper, drawn with paths: the small sheets that are files, and the sheet that asks a question.

use gpui::{
    Background, Bounds, Hsla, PathBuilder, Pixels, Point, Window, linear_color_stop,
    linear_gradient, point, px,
};

use crate::theme::Theme;

/// A sheet of paper lying on the water, seen from above.
#[derive(Clone, Copy, Debug)]
pub struct Sheet {
    pub middle: Point<Pixels>,
    pub width: f32,
    pub height: f32,
    /// Turned clockwise by this many radians.
    pub turn: f32,
    /// How big the folded corner is.
    pub fold: f32,
    /// Rounding of the corners.
    pub round: f32,
}

impl Sheet {
    /// A file, `scale` times its usual size.
    pub fn file(middle: Point<Pixels>, turn: f32, scale: f32) -> Self {
        Self {
            middle,
            width: FILE.0 * scale,
            height: FILE.1 * scale,
            turn,
            fold: 12. * scale,
            round: 2.5 * scale,
        }
    }

    /// The sheet that fills `bounds`, for words. Without a `fold` it is only a slip.
    pub fn filling(bounds: Bounds<Pixels>, fold: f32) -> Self {
        Self {
            middle: bounds.center(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
            turn: 0.,
            fold,
            round: 6.,
        }
    }

    /// A spot of the sheet, from its middle, on the window.
    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        let (sin, cos) = self.turn.sin_cos();
        point(
            self.middle.x + px(x * cos - y * sin),
            self.middle.y + px(x * sin + y * cos),
        )
    }

    /// The outline, `more` pixels outside the paper, with the corner cut off along its fold.
    fn outline(&self, mut path: PathBuilder, more: f32) -> Option<gpui::Path> {
        let (w, h) = (self.width / 2. + more, self.height / 2. + more);
        let r = (self.round + more).max(0.);
        // Outside the paper the cut is parallel to the fold.
        let f = self.fold + more * 0.586;
        path.move_to(self.at(-w + r, -h));
        if self.fold > 0. {
            path.line_to(self.at(w - f, -h));
            path.line_to(self.at(w, -h + f));
        } else {
            path.line_to(self.at(w - r, -h));
            path.curve_to(self.at(w, -h + r), self.at(w, -h));
        }
        path.line_to(self.at(w, h - r));
        path.curve_to(self.at(w - r, h), self.at(w, h));
        path.line_to(self.at(-w + r, h));
        path.curve_to(self.at(-w, h - r), self.at(-w, h));
        path.line_to(self.at(-w, -h + r));
        path.curve_to(self.at(-w + r, -h), self.at(-w, -h));
        path.close();
        path.build().ok()
    }

    /// A soft shadow for what the sheet lies on, `lift` pixels under it.
    pub fn paint_shadow(&self, lift: f32, color: Hsla, window: &mut Window) {
        // Fine enough that no step can be seen, and together always as dark.
        let layers = (lift * 2.).clamp(9., 32.) as usize;
        let under = Self {
            middle: self.middle + point(px(lift * 0.35), px(lift * 0.75)),
            ..*self
        };
        for layer in 0..layers {
            let more = lift * (0.85 - 1.5 * layer as f32 / layers as f32);
            if let Some(path) = under.outline(PathBuilder::fill(), more) {
                window.paint_path(path, color.opacity(0.306 / layers as f32));
            }
        }
    }

    /// The paper, `edge` strong at its rim in the colour of a lotus.
    pub fn paint(&self, theme: &Theme, edge: f32, window: &mut Window) {
        if let Some(path) = self.outline(PathBuilder::fill(), 0.) {
            // The far corner lies a little lower, away from the light.
            let low = theme.paper.blend(theme.fold.opacity(0.42));
            window.paint_path(path, shade(theme.paper, low));
        }
        if let Some(path) = self.outline(PathBuilder::stroke(px(1.)), -0.5) {
            window.paint_path(path, theme.rim.opacity(0.75));
        }
        if edge > 0.01
            && let Some(path) = self.outline(PathBuilder::stroke(px(2.4)), -0.6)
        {
            window.paint_path(path, theme.lotus_edge.opacity(edge.min(1.)));
        }
        if self.fold > 0. {
            self.paint_fold(theme, edge, window);
        }
    }

    fn paint_fold(&self, theme: &Theme, edge: f32, window: &mut Window) {
        let (w, h, f) = (self.width / 2., self.height / 2., self.fold);
        let corner = |at: f32| {
            let mut path = PathBuilder::fill();
            path.move_to(self.at(w - f, -h));
            path.line_to(self.at(w, -h + f));
            path.line_to(self.at(w - f + at, -h + f));
            path.curve_to(
                self.at(w - f, -h + f - at),
                self.at(w - f + at * 0.25, -h + f - at * 0.25),
            );
            path.close();
            path.build().ok()
        };
        // The fold keeps a little light from the sheet beside it.
        let below = Self {
            middle: self.middle + point(px(-0.7), px(1.3)),
            ..*self
        };
        if let Some(path) = {
            let mut path = PathBuilder::fill();
            path.move_to(below.at(w - f, -h + 1.));
            path.line_to(below.at(w - 1., -h + f));
            path.line_to(below.at(w - f, -h + f));
            path.close();
            path.build().ok()
        } {
            window.paint_path(path, theme.shadow.opacity(0.16));
        }
        if let Some(path) = corner(self.round) {
            let color = theme
                .fold
                .blend(theme.lotus_edge.opacity(edge.min(1.) * 0.35));
            window.paint_path(
                path,
                shade(theme.fold.blend(theme.paper.opacity(0.6)), color),
            );
        }
    }
}

/// The width and height of a file.
pub const FILE: (f32, f32) = (40., 50.);

/// From the light in the upper left to away from it.
fn shade(light: Hsla, dark: Hsla) -> Background {
    linear_gradient(
        155.,
        linear_color_stop(light, 0.35),
        linear_color_stop(dark, 1.),
    )
}

impl Sheet {
    /// Fills the sheet from its foot up to `part` of its height: how much has arrived, for those
    /// who want less motion.
    pub fn paint_part(&self, part: f32, color: Hsla, window: &mut Window) {
        let (w, h) = (self.width / 2. - 1., self.height / 2. - 1.);
        // Full is up to the fold, which keeps its own shape.
        let top = h - (2. * h - self.fold) * part.clamp(0., 1.);
        let mut path = PathBuilder::fill();
        path.move_to(self.at(-w, top));
        path.line_to(self.at(w, top));
        path.line_to(self.at(w, h));
        path.line_to(self.at(-w, h));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

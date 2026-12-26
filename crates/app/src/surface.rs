//! The water of this window: what `pond-water` works out, as pictures that GPUI can paint.

use std::sync::Arc;

use gpui::{Bounds, Corners, Pixels, RenderImage, Window, point, px, size};
use image::{Frame, RgbaImage};
use pond_water::{Light, Mood, Shadow, Water};

use crate::layout::Spot;

/// Pixels of the water's picture for each logical one. Nothing on the water is finer than three
/// logical pixels, so more would only cost time.
const DETAIL: f32 = 2. / 3.;
/// And no more than this many in all, on a very big screen.
const MOST_PIXELS: f32 = 1_000_000.;
/// The water is worked out anew at most this often a second, whatever the screen does.
const RATE: f32 = 70.;

pub struct Surface {
    pub water: Water,
    pub shadow: Shadow,
    light: Light,
    mood: Mood,
    width: f32,
    height: f32,
    picture: Option<Arc<RenderImage>>,
    /// Time that has passed on the water since the picture was made.
    owed: f32,
    /// Something but the waves has changed the picture.
    stale: bool,
}

impl Surface {
    pub fn new(width: f32, height: f32, mood: Mood) -> Self {
        let scale = (MOST_PIXELS / (width * height)).sqrt().min(DETAIL);
        Self {
            water: Water::new(width, height),
            shadow: Shadow::new(width, height),
            light: Light::new(width, height, scale, mood),
            mood,
            width,
            height,
            picture: None,
            owed: 0.,
            stale: true,
        }
    }

    pub fn fits(&self, width: f32, height: f32, mood: Mood) -> bool {
        (self.width, self.height, self.mood) == (width, height, mood)
    }

    /// The shadows are others now.
    pub fn touch(&mut self) {
        self.stale = true;
    }

    /// Lets time pass on the water, and says whether the waves have moved. What floats is bent anew
    /// only then.
    pub fn advance(&mut self, seconds: f32) -> bool {
        if self.water.is_still() {
            self.owed = 0.;
            return false;
        }
        self.owed += seconds;
        if self.owed < 1. / RATE {
            return false;
        }
        self.water.advance(self.owed.min(0.05));
        self.owed = 0.;
        self.stale = true;
        true
    }

    /// Makes the picture anew if it has to be.
    pub fn picture(&mut self, window: &mut Window) -> Option<Arc<RenderImage>> {
        if self.stale || self.picture.is_none() {
            self.stale = false;
            let mut pixels = Vec::new();
            self.light.draw(&self.water, &self.shadow, &mut pixels);
            let (w, h) = self.light.size();
            if let Some(old) = self.picture.take() {
                let _ = window.drop_image(old);
            }
            self.picture = image_of(pixels, w, h);
        }
        self.picture.clone()
    }

    /// Lets go of the picture, before the window it is in goes.
    pub fn release(&mut self, window: &mut Window) {
        if let Some(old) = self.picture.take() {
            let _ = window.drop_image(old);
        }
    }

    /// How far something afloat at `spot` is moved by the waves under it.
    pub fn ride(&self, spot: Spot) -> Spot {
        if self.water.is_still() {
            return Spot::default();
        }
        let (sx, sy) = self.water.slope(spot.x, spot.y);
        let height = self.water.height(spot.x, spot.y);
        Spot::new(
            (-sx * 7.).clamp(-3.5, 3.5),
            (-height * 9. - sy * 5.).clamp(-4.5, 4.5),
        )
    }

    /// How far something light leans at `spot`, in radians.
    pub fn lean(&self, spot: Spot) -> f32 {
        if self.water.is_still() {
            return 0.;
        }
        let (sx, sy) = self.water.slope(spot.x, spot.y);
        ((sx - sy) * 0.35).clamp(-0.07, 0.07)
    }

    /// Whether waves reach what floats at `spot` and is `radius` wide.
    pub fn moves(&self, spot: Spot, radius: f32) -> bool {
        const SEEN: f32 = 0.006;
        if self.water.is_still() {
            return false;
        }
        (-2..=2).any(|row| {
            (-2..=2).any(|column| {
                let x = spot.x + column as f32 * radius * 0.5;
                let y = spot.y + row as f32 * radius * 0.5;
                let (sx, sy) = self.water.slope(x, y);
                sx.abs() + sy.abs() > SEEN
            })
        })
    }
}

/// Pixels in the order that GPUI keeps them: blue, green, red and straight alpha.
pub fn image_of(pixels: Vec<u8>, width: usize, height: usize) -> Option<Arc<RenderImage>> {
    let image = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(image)])))
}

/// Paints a picture so that it fills `width` by `height` around `middle`.
pub fn paint(
    picture: Arc<RenderImage>,
    middle: Spot,
    width: f32,
    height: f32,
    window: &mut Window,
) {
    let corner = point(px(middle.x - width / 2.), px(middle.y - height / 2.));
    let bounds: Bounds<Pixels> = Bounds::new(corner, size(px(width), px(height)));
    let _ = window.paint_image(bounds, bounds, Corners::default(), picture, 0, false);
}

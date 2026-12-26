//! The colours of everything but the water, for the day and for the night. `DESIGN.md` says what
//! each is for. The water and the leaves have theirs in `pond-water`.

use gpui::{Hsla, WindowAppearance, rgb};
use pond_water::Mood;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// Text on the water.
    pub ink: Hsla,
    /// Text on a leaf, and the drawing of the device over it.
    pub leaf_ink: Hsla,
    pub leaf_soft: Hsla,
    pub paper: Hsla,
    /// The back of the paper, where a corner is folded over.
    pub fold: Hsla,
    /// The rim of the paper, a little darker than it.
    pub rim: Hsla,
    pub paper_ink: Hsla,
    pub paper_soft: Hsla,
    /// This needs you, or is yours now. Nothing else has this colour.
    pub lotus: Hsla,
    pub lotus_over: Hsla,
    pub lotus_ink: Hsla,
    /// The edge of a file that has just come.
    pub lotus_edge: Hsla,
    /// What is switched on.
    pub leaf: Hsla,
    pub shadow: Hsla,
}

pub fn mood(appearance: WindowAppearance) -> Mood {
    // On Windows, GPUI can't be told to look otherwise than the system does.
    #[cfg(all(windows, feature = "pictures"))]
    if crate::driven() {
        match std::env::var("POND_MOOD").as_deref() {
            Ok("day") => return Mood::Day,
            Ok("night") => return Mood::Night,
            _ => {}
        }
    }
    match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => Mood::Day,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Mood::Night,
    }
}

impl Theme {
    pub fn of(mood: Mood) -> Self {
        let hex = |color: u32| Hsla::from(rgb(color));
        match mood {
            Mood::Day => Self {
                ink: hex(0x04211f),
                leaf_ink: hex(0x12300f),
                leaf_soft: hex(0x1f4019),
                paper: hex(0xfdfcf8),
                fold: hex(0xe6e6dd),
                rim: hex(0xcfd6cd),
                paper_ink: hex(0x1a2a28),
                paper_soft: hex(0x566663),
                lotus: hex(0xf5a5be),
                lotus_over: hex(0xf8b6ca),
                lotus_ink: hex(0x471022),
                lotus_edge: hex(0xec6f96),
                leaf: hex(0x4f8a3a),
                shadow: hex(0x06302c),
            },
            Mood::Night => Self {
                ink: hex(0xe0efec),
                leaf_ink: hex(0xe9f3e6),
                leaf_soft: hex(0xc6d9c6),
                paper: hex(0xc2bdb2),
                fold: hex(0xa49f94),
                rim: hex(0x8f8b81),
                paper_ink: hex(0x17211f),
                paper_soft: hex(0x3b4744),
                lotus: hex(0xe795af),
                lotus_over: hex(0xeea6bc),
                lotus_ink: hex(0x3d0d1d),
                lotus_edge: hex(0xe0688f),
                leaf: hex(0x3f7040),
                shadow: hex(0x000507),
            },
        }
    }
}

/// How well one colour can be read on another, from 1 to 21, as WCAG 2 reckons it.
#[cfg(test)]
pub fn contrast(one: [f32; 3], two: [f32; 3]) -> f32 {
    let light = |color: [f32; 3]| {
        let [r, g, b] = color.map(|v| {
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (one, two) = (light(one), light(two));
    (one.max(two) + 0.05) / (one.min(two) + 0.05)
}

#[cfg(test)]
mod tests {
    use gpui::Rgba;
    use pond_water::{Leaf, Light, Look, Shadow, Water};

    use super::*;
    use crate::afloat::{BACK_LEAF, BACK_WORDS};

    fn parts(color: Hsla) -> [f32; 3] {
        let Rgba { r, g, b, .. } = color.into();
        [r, g, b]
    }

    fn seen(pixel: &[u8]) -> [f32; 3] {
        [pixel[2], pixel[1], pixel[0]].map(|v| f32::from(v) / 255.)
    }

    /// The least contrast of `ink` with any of `pixels`.
    fn least(ink: Hsla, pixels: &[u8]) -> f32 {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[3] == 255)
            .map(|pixel| contrast(parts(ink), seen(pixel)))
            .fold(f32::MAX, f32::min)
    }

    #[test]
    fn text_on_the_water_is_readable_everywhere_even_over_waves() {
        let (w, h) = (860., 600.);
        for mood in [Mood::Day, Mood::Night] {
            let ink = Theme::of(mood).ink;
            let mut light = Light::new(w, h, 1., mood);
            let mut shadow = Shadow::new(w, h);
            shadow.fresh();
            let mut water = Water::new(w, h);
            let mut pixels = Vec::new();
            light.draw(&water, &shadow, &mut pixels);
            assert!(least(ink, &pixels) >= 4.5, "{mood:?}, still");
            // The biggest drop there is, and a wake. Its first moment is under what fell in.
            water.drop(300., 250., 10., 0.6);
            for frame in 0..90 {
                let bob = (frame as f32 / 60. * 5. * std::f32::consts::TAU).sin();
                water.press(500. + frame as f32 * 3., 480., 8., 0.1 * bob);
                water.advance(1. / 60.);
                if frame > 20 && frame % 6 == 0 {
                    light.draw(&water, &shadow, &mut pixels);
                    let least = least(ink, &pixels);
                    // Seen red: crests that glitter by night as they do by day, at 1.7.
                    assert!(least >= 4.5, "{mood:?}, {least} at frame {frame}");
                }
            }
        }
    }

    #[test]
    fn text_on_any_leaf_is_readable() {
        for mood in [Mood::Day, Mood::Night] {
            let theme = Theme::of(mood);
            for seed in 0..24u8 {
                let look = Look::of(&[seed; 32]);
                let leaf = Leaf::new(look, 60., 1., mood);
                let mut pixels = Vec::new();
                leaf.draw(&Water::new(200., 200.), 100., 100., &mut pixels);
                // Text stands in the middle, away from the lips of the notch.
                let side = leaf.side();
                let radii = |at: usize| (at as f32 - side as f32 / 2.) / 60.;
                let inner: Vec<u8> = pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| {
                        let (x, y) = (radii(at % side), radii(at / side));
                        y.abs() < 0.55 && look.inside(x, y) > 0.06
                    })
                    .flat_map(|(_, pixel)| pixel.iter().copied())
                    .collect();
                // Text needs 4.5 to 1, and a drawing 3 to 1.
                for (ink, enough) in [(theme.leaf_ink, 4.5), (theme.leaf_soft, 3.)] {
                    let least = least(ink, &inner);
                    assert!(least >= enough, "{mood:?}, leaf {seed}: {least}");
                }
            }
        }
    }

    #[test]
    fn names_are_still_readable_while_another_pad_would_get_the_file() {
        let (w, h) = (300., 300.);
        for mood in [Mood::Day, Mood::Night] {
            let ink = parts(Theme::of(mood).leaf_ink);
            let mut under = Vec::new();
            let mut shadow = Shadow::new(w, h);
            shadow.fresh();
            Light::new(w, h, 1., mood).draw(&Water::new(w, h), &shadow, &mut under);
            let water = seen(&under[(150 * 300 + 150) * 4..][..4]);
            for seed in 0..24u8 {
                let mut pixels = Vec::new();
                let leaf = Leaf::new(Look::of(&[seed; 32]), 60., 1., mood);
                leaf.draw(&Water::new(w, h), 150., 150., &mut pixels);
                let side = leaf.side();
                let leaf = seen(&pixels[(side / 2 * side + side / 2) * 4..][..4]);
                let mix = |over: [f32; 3], under: [f32; 3], less: f32| {
                    std::array::from_fn(|i| over[i] + (under[i] - over[i]) * less)
                };
                let ground = mix(leaf, water, BACK_LEAF);
                let words = mix(ink, ground, BACK_WORDS);
                // Seen red: both at 0.38, where it is 3.3 by day.
                let found = contrast(words, ground);
                assert!(found >= 4.5, "{mood:?}, leaf {seed}: {found}");
            }
        }
    }

    #[test]
    fn text_on_paper_and_on_lotus_is_readable() {
        for mood in [Mood::Day, Mood::Night] {
            let t = Theme::of(mood);
            for (ink, ground) in [
                (t.paper_ink, t.paper),
                (t.paper_soft, t.paper),
                (t.lotus_ink, t.lotus),
                (t.lotus_ink, t.lotus_over),
            ] {
                assert!(contrast(parts(ink), parts(ground)) >= 4.5, "{mood:?}");
            }
        }
    }
}

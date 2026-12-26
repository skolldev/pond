//! Writes pictures of the pond with a few pads on it, and says what a frame costs.
//!
//! `cargo run --release -p pond-water --example still DIR [SCALE]`
use pond_water::{Leaf, Light, Look, Mood, Shadow, Water};
use std::time::Instant;

const W: f32 = 860.;
const H: f32 = 600.;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let out = arguments.next().expect("a directory for the pictures");
    let scale: f32 = arguments.next().map_or(2., |s| s.parse().expect("a scale"));
    let pads = [
        (250., 170., 66., 3u8),
        (470., 130., 62., 11),
        (650., 235., 66., 5),
        (400., 320., 60., 9),
        (430., 575., 88., 1),
    ];
    for (mood, name) in [(Mood::Day, "day"), (Mood::Night, "night")] {
        let mut light = Light::new(W, H, 1., mood);
        let mut water = Water::new(W, H);
        let mut shadow = Shadow::new(W, H);
        let mut leaves = Vec::new();
        for (x, y, radius, seed) in pads {
            let look = Look::of(&[seed; 32]);
            shadow.leaf(&look, x, y, radius, 5., 1.);
            let start = Instant::now();
            leaves.push((Leaf::new(look, radius, scale, mood), x, y));
            if seed == 3 {
                println!("{name}: a leaf grows in {:.2} ms", ms(start));
            }
        }
        let mut pixels = Vec::new();
        light.draw(&water, &shadow, &mut pixels);
        let save = |water: &Water, pixels: &[u8], kind: &str| {
            let path = format!("{out}/water-{name}-{kind}.png");
            picture(&leaves, water, pixels, scale, &path);
        };
        save(&water, &pixels, "still");
        // Something falls in, while a file is on its way from the shore with its wake.
        let (mut surface, mut pad, mut bent) = (0., 0., Vec::new());
        for frame in 0..130 {
            if frame == 80 {
                water.drop(640., 200., 9., 0.55);
            }
            if frame == 0 {
                water.drop(430., 500., 9., 0.4);
            }
            let part = frame as f32 / 130.;
            let bob = (frame as f32 / 60. * 5. * std::f32::consts::TAU).sin();
            water.press(430. - 200. * part, 500. - 290. * part, 8., 0.10 * bob);
            let start = Instant::now();
            water.advance(1. / 60.);
            light.draw(&water, &shadow, &mut pixels);
            surface += ms(start);
            let start = Instant::now();
            leaves[0]
                .0
                .draw(&water, leaves[0].1, leaves[0].2, &mut bent);
            pad += ms(start);
        }
        println!(
            "{name}: water {:.2} ms, a pad {:.2} ms a frame",
            surface / 130.,
            pad / 130.
        );
        let mut bright: Vec<f32> = pixels.as_chunks::<4>().0.iter().map(luminance).collect();
        bright.sort_by(f32::total_cmp);
        println!(
            "{name}: luminance {:.3} to {:.3}",
            bright[0],
            bright[bright.len() - 1]
        );
        save(&water, &pixels, "waves");
    }
}

fn luminance(bgra: &[u8; 4]) -> f32 {
    let linear = |v: u8| (f32::from(v) / 255.).powf(2.2);
    0.2126 * linear(bgra[2]) + 0.7152 * linear(bgra[1]) + 0.0722 * linear(bgra[0])
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.
}

fn picture(leaves: &[(Leaf, f32, f32)], water: &Water, under: &[u8], scale: f32, path: &str) {
    let (w, h) = ((W * scale) as usize, (H * scale) as usize);
    let mut rgb = vec![0u8; w * h * 3];
    for (at, pixel) in rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((at % w) as f32 / scale, (at / w) as f32 / scale);
        let from = (y as usize * W as usize + x as usize) * 4;
        pixel.copy_from_slice(&[under[from + 2], under[from + 1], under[from]]);
    }
    let mut bent = Vec::new();
    for (leaf, x, y) in leaves {
        leaf.draw(water, *x, *y, &mut bent);
        let side = leaf.side();
        let left = (x * scale) as isize - side as isize / 2;
        let top = (y * scale) as isize - side as isize / 2;
        for (at, from) in bent.as_chunks::<4>().0.iter().enumerate() {
            let column = left + (at % side) as isize;
            let row = top + (at / side) as isize;
            if column < 0 || row < 0 || column >= w as isize || row >= h as isize {
                continue;
            }
            let to = &mut rgb[(row as usize * w + column as usize) * 3..][..3];
            let a = u32::from(from[3]);
            for (to, from) in to.iter_mut().zip([from[2], from[1], from[0]]) {
                *to = ((u32::from(from) * a + u32::from(*to) * (255 - a)) / 255) as u8;
            }
        }
    }
    image::save_buffer(path, &rgb, w as u32, h as u32, image::ColorType::Rgb8).unwrap();
}

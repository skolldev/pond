//! Draws Pond's icon at every size a Mac asks for: one lily pad on jade water, a single ring around
//! it, and a white sheet that has just arrived.
//!
//! `cargo run --release -p pond-water --example icon DIR.iconset`, and then `iconutil -c icns` makes
//! one file of them. `scripts/bundle.sh` does both.
//!
//! `icon FILE.ico` makes the one for Windows, `crates/app/assets/pond.ico`, which is kept with the
//! source. There the tile fills the icon, as is usual.
//!
//! Each size is drawn for itself. The small ones have a bigger pad and sheet and a thicker ring,
//! because what is fine at 512 pixels is only noise at 32.

use pond_water::{Leaf, Look, Mood, Water};

/// The icon is measured in 1024 units a side, as Apple's own grid is, with the tile in the middle.
const SIDE: f32 = 1024.;
const TILE: f32 = 412.;
const CORNER: f32 = 222.;
/// Makes the tile fill the icon.
const FILLED: f32 = 1.22;
/// 2 would be a plain circle in the corner.
const BEND: f32 = 2.5;
/// The leaf is drawn as if it were this wide in the window, which gives its veins their weight.
const RADIUS: f32 = 66.;

type Rgb = [f32; 3];

const FAR: Rgb = [0.565, 0.890, 0.780];
const NEAR: Rgb = [0.055, 0.520, 0.455];
const DEEP: Rgb = [0.005, 0.250, 0.235];
const PAPER: Rgb = [0.995, 0.992, 0.975];
const FOLD: Rgb = [0.835, 0.862, 0.838];

/// What is drawn bolder the smaller it gets.
struct Art {
    pad: (f32, f32, f32),
    ring: f32,
    ring_width: f32,
    ring_strength: f32,
    sheet: (f32, f32, f32, f32),
    fold: f32,
}

fn art(pixels: u32) -> Art {
    if pixels <= 16 {
        // No ring: there is no room for one that could be told from the edge.
        Art {
            pad: (506., 530., 318.),
            ring: 390.,
            ring_width: 24.,
            ring_strength: 0.,
            sheet: (524., 500., 290., 360.),
            fold: 104.,
        }
    } else if pixels <= 32 {
        Art {
            pad: (500., 540., 268.),
            ring: 338.,
            ring_width: 27.,
            ring_strength: 1.5,
            sheet: (520., 500., 236., 296.),
            fold: 84.,
        }
    } else if pixels <= 64 {
        Art {
            pad: (498., 546., 252.),
            ring: 330.,
            ring_width: 23.,
            ring_strength: 1.25,
            sheet: (522., 500., 212., 268.),
            fold: 74.,
        }
    } else {
        Art {
            pad: (496., 550., 240.),
            ring: 326.,
            ring_width: 19.,
            ring_strength: 1.,
            sheet: (524., 502., 192., 244.),
            fold: 64.,
        }
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("a directory to draw into");
    if out.ends_with(".ico") {
        std::fs::write(out, ico(&[16, 20, 24, 32, 40, 48, 64, 256])).expect("write the icon");
        return;
    }
    std::fs::create_dir_all(&out).expect("make the directory");
    for points in [16u32, 32, 128, 256, 512] {
        for scale in [1, 2] {
            let pixels = points * scale;
            let mark = if scale == 2 { "@2x" } else { "" };
            let path = format!("{out}/icon_{points}x{points}{mark}.png");
            let icon = draw(pixels, 1.);
            image::save_buffer(path, &icon, pixels, pixels, image::ColorType::Rgba8)
                .expect("write the picture");
        }
    }
}

/// One file of all the sizes, each as a PNG.
fn ico(sizes: &[u32]) -> Vec<u8> {
    let pictures: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&pixels| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_raw(pixels, pixels, draw(pixels, FILLED))
                .expect("a picture of that size")
                .write_to(&mut png, image::ImageFormat::Png)
                .expect("write to memory");
            png.into_inner()
        })
        .collect();
    let mut out = [0u16, 1, sizes.len() as u16].map(u16::to_le_bytes).concat();
    let mut at = 6 + 16 * sizes.len();
    for (&pixels, picture) in sizes.iter().zip(&pictures) {
        // 256 is written as 0.
        out.extend([pixels as u8, pixels as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((picture.len() as u32).to_le_bytes());
        out.extend((at as u32).to_le_bytes());
        at += picture.len();
    }
    out.extend(pictures.concat());
    out
}

/// `zoom` is how much bigger than on a Mac everything is.
fn draw(pixels: u32, zoom: f32) -> Vec<u8> {
    let art = art(pixels);
    // Drawn finer than it is needed, and then averaged.
    let finer = if pixels <= 64 {
        8
    } else if pixels <= 256 {
        4
    } else {
        2
    };
    let side = (pixels * finer) as usize;
    let unit = side as f32 / SIDE * zoom;
    let look = look();
    let leaf = Leaf::new(look, RADIUS, art.pad.2 * unit / RADIUS, Mood::Day);
    let mut leaf_pixels = Vec::new();
    // On still water, somewhere in the middle of a pond.
    leaf.draw(&Water::new(400., 400.), 200., 200., &mut leaf_pixels);

    let fine: Vec<[f32; 4]> = (0..side * side)
        .map(|at| {
            let x = ((at % side) as f32 + 0.5 - side as f32 / 2.) / unit + SIDE / 2.;
            let y = ((at / side) as f32 + 0.5 - side as f32 / 2.) / unit + SIDE / 2.;
            let on_leaf = |x: f32, y: f32| {
                let middle = leaf.side() as f32 / 2.;
                let column = (x - art.pad.0) * unit + middle;
                let row = (y - art.pad.1) * unit + middle;
                if column < 0. || row < 0. || column >= leaf.side() as f32 {
                    return [0.; 4];
                }
                let at = (row as usize * leaf.side() + column as usize) * 4;
                let pixel = leaf_pixels.get(at..at + 4);
                pixel.map_or([0.; 4], |p| {
                    [p[2], p[1], p[0], p[3]].map(|part| f32::from(part) / 255.)
                })
            };
            shade(x, y, &art, &look, unit, on_leaf)
        })
        .collect();

    let mut icon = Vec::with_capacity((pixels * pixels * 4) as usize);
    let finer = finer as usize;
    for row in 0..pixels as usize {
        for column in 0..pixels as usize {
            let mut sum = [0f32; 4];
            for dy in 0..finer {
                for dx in 0..finer {
                    let from = fine[(row * finer + dy) * side + column * finer + dx];
                    for part in 0..3 {
                        sum[part] += from[part] * from[3];
                    }
                    sum[3] += from[3];
                }
            }
            let alpha = sum[3] / (finer * finer) as f32;
            for part in &sum[..3] {
                let part = if sum[3] > 0. { part / sum[3] } else { 0. };
                icon.push((part.clamp(0., 1.) * 255.).round() as u8);
            }
            icon.push((alpha * 255.).round() as u8);
        }
    }
    icon
}

/// A leaf of a fresh green and of the usual size, with the notch where the sheet isn't.
fn look() -> Look {
    Look::of(&[221; 32]).turned(2.55)
}

/// The colour at a spot of the icon, and how much of it there is.
fn shade(
    x: f32,
    y: f32,
    art: &Art,
    look: &Look,
    unit: f32,
    on_leaf: impl Fn(f32, f32) -> [f32; 4],
) -> [f32; 4] {
    let middle = SIDE / 2.;
    // Softer by a pixel at each edge, for the average to work with.
    let soft = 0.7 / unit;
    let tile = |dy: f32, grow: f32| {
        // Straight sides that go over into the corners without a seam.
        let u = ((x - middle).abs() - TILE + CORNER).max(0.);
        let v = ((y - middle - dy).abs() - TILE + CORNER).max(0.);
        CORNER - (u.powf(BEND) + v.powf(BEND)).powf(1. / BEND) + grow
    };
    let inside = tile(0., 0.);
    let covered = step(inside, soft);
    // What the tile itself throws on whatever lies behind it.
    let thrown = smooth((tile(12., 16.) + 14.) / 44.) * 0.26;
    if covered <= 0. {
        return [0., 0.09, 0.08, thrown];
    }

    let down = ((y - (middle - TILE)) / (2. * TILE)).clamp(0., 1.);
    let mut colour = mix(FAR, NEAR, smooth(down * 1.04));
    // A soft cloud mirrored near the top.
    let cloud = (-((x - 690.) / 260.).powi(2) - ((y - 215.) / 74.).powi(2)).exp()
        + 0.7 * (-((x - 360.) / 200.).powi(2) - ((y - 160.) / 46.).powi(2)).exp();
    colour = mix(colour, [0.95, 1., 0.965], 0.34 * cloud.min(1.));
    colour = mix(colour, DEEP, 0.22 * smooth((down - 0.62) / 0.5));

    // The ring: a slope towards the light in the upper left is bright, and one away from it dark.
    let (dx, dy) = (x - art.pad.0, y - art.pad.1);
    let away = dx.hypot(dy).max(1.);
    let off = (away - art.ring) / art.ring_width;
    let crest = (-off * off).exp();
    let slope = 2. * off * crest * (dx * -0.55 + dy * -0.83) / away;
    let light = (slope * 0.62 + crest * 0.34) * art.ring_strength;
    colour = if light > 0. {
        mix(colour, [0.93, 1., 0.965], light.min(0.92))
    } else {
        mix(colour, DEEP, (-light * 0.8).min(0.7))
    };

    // The pad, and its shadow in the water.
    let leaf_under = |lift: f32, soft: f32| {
        let (dx, dy) = (dx - lift * 0.62, dy - lift);
        smooth((look.inside(dx / art.pad.2, dy / art.pad.2) * art.pad.2 + soft) / (2. * soft))
    };
    colour = mix(colour, DEEP, 0.62 * leaf_under(24., 30.));
    let [r, g, b, a] = on_leaf(x, y);
    // Fresher than in the window, where words have to stand on it.
    let leaf = mix([r, g, b], [0.62, 0.90, 0.36], 0.30);
    colour = mix(colour, leaf, a);

    // The sheet, a little askew.
    let (sin, cos) = 0.13f32.sin_cos();
    let paper = |lift: f32| {
        let (dx, dy) = (x - art.sheet.0 - lift * 0.62, y - art.sheet.1 - lift);
        let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let (w, h) = (art.sheet.2 / 2., art.sheet.3 / 2.);
        let round = 14.;
        let (ox, oy) = (u.abs() - w + round, v.abs() - h + round);
        let box_of = round - ox.max(0.).hypot(oy.max(0.)) - ox.max(oy).min(0.);
        // The upper right corner is folded over: outside of its line there is no paper.
        let cut = ((w - art.fold - u) + (v + h)) * std::f32::consts::FRAC_1_SQRT_2;
        (box_of.min(cut), cut, u, v, w, h)
    };
    let under = smooth((paper(17.).0 + 24.) / 48.);
    colour = mix(colour, [0.03, 0.20, 0.10], 0.50 * under);
    let (inside_paper, cut, u, v, w, h) = paper(0.);
    let sheet = step(inside_paper, soft);
    if sheet > 0. {
        let mut white = mix(
            PAPER,
            [0.925, 0.95, 0.93],
            ((v + h) / (2. * h)).clamp(0., 1.) * 0.7,
        );
        // The flap lies on the paper, beside the fold, and throws a small shadow on it.
        let is_flap = u > w - art.fold && v < -h + art.fold;
        if is_flap {
            white = mix(FOLD, [0.93, 0.95, 0.93], (cut / art.fold).clamp(0., 1.));
        } else {
            let (fx, fy) = (w - art.fold - u, v + h - art.fold);
            let near = (fx.max(0.)).hypot(fy.max(0.));
            let beside = u > w - art.fold - 30. && v < -h + art.fold + 30.;
            if beside {
                white = mix(white, [0.42, 0.52, 0.48], 0.26 * (1. - near / 30.).max(0.));
            }
        }
        colour = mix(colour, white, sheet);
    }

    // The tile's own edge catches the light above, and loses it below.
    let rim = (1. - (inside - 3.).abs() / 5.).clamp(0., 1.);
    colour = if y < middle {
        mix(colour, [1., 1., 1.], 0.36 * rim * (1. - down * 2.).max(0.))
    } else {
        mix(colour, DEEP, 0.30 * rim * (down * 2. - 1.))
    };
    let alpha = covered + thrown * (1. - covered);
    [colour[0], colour[1], colour[2], alpha]
}

fn mix(a: Rgb, b: Rgb, part: f32) -> Rgb {
    std::array::from_fn(|at| a[at] + (b[at] - a[at]) * part)
}

fn smooth(part: f32) -> f32 {
    let part = part.clamp(0., 1.);
    part * part * (3. - 2. * part)
}

/// From 0 outside an edge to 1 inside it, over a width of twice `soft`.
fn step(inside: f32, soft: f32) -> f32 {
    (inside / (2. * soft) + 0.5).clamp(0., 1.)
}

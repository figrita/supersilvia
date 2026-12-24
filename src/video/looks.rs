// SPDX-License-Identifier: AGPL-3.0-or-later

//! The color looks that come with supersilvia, and the picture every look is shown on.
//!
//! A look here is a function from a color to a color. It is made into the table a `.cube` file
//! holds ([`cube::Table`]), so a shader draws one of these and a file's the same way.
//!
//! What each of them keeps to: a gray ramp always rises, black and white stay where the look means
//! them to be, no hue passes another, and none is so steep that eight bits show as bands.
//!
//! The picture is drawn by the numbers below: a sky, a cloud, hills, a tree, two people and a ramp
//! of grays.

use super::cube::{Read, Table};
use super::png::Image;
use std::sync::{LazyLock, OnceLock};

/// Red, green and blue, 0 to 1.
type Rgb = [f32; 3];

/// One look of ours.
#[derive(Debug, Clone, Copy)]
pub struct Ready {
    /// What a project names it by.
    pub key: &'static str,
    pub name: &'static str,
    of: fn(Rgb) -> Rgb,
}

/// All of them, in the order they are offered.
pub const READY: [Ready; 12] = [
    ready("warm", "Warm", warm),
    ready("cool", "Cool", cool),
    ready("golden", "Golden hour", golden),
    ready("teal", "Teal and orange", teal),
    ready("faded", "Faded film", faded),
    ready("bleach", "Bleach bypass", bleach),
    ready("noir", "Noir", noir),
    ready("soft", "Black and white", soft),
    ready("sepia", "Sepia", sepia),
    ready("vivid", "Vivid", vivid),
    ready("night", "Night", night),
    ready("cross", "Cross process", cross),
];

const fn ready(key: &'static str, name: &'static str, of: fn(Rgb) -> Rgb) -> Ready {
    Ready { key, name, of }
}

/// The entries along a side of a look's table. Between two of them no look is more than two levels
/// in 255 from its function.
const SIDE: usize = 33;

/// The tables made so far. A look is made once, whatever number of nodes have it.
static MADE: [OnceLock<Read>; READY.len()] = [const { OnceLock::new() }; READY.len()];

/// The place in [`READY`] of the look a project names `key`.
pub fn find(key: &str) -> Option<usize> {
    READY.iter().position(|look| look.key == key)
}

/// The look at this place in [`READY`], where its table has been made.
pub fn made(at: usize) -> Option<&'static Read> {
    MADE[at].get()
}

/// The look at this place in [`READY`], its table made where it has not been, which takes some
/// milliseconds: **call this on a worker.**
pub fn make(at: usize) -> &'static Read {
    MADE[at].get_or_init(|| READY[at].table().into())
}

impl Ready {
    /// What a color turns into.
    pub fn color(&self, color: Rgb) -> Rgb {
        (self.of)(color.map(|v| v.clamp(0.0, 1.0))).map(|v| v.clamp(0.0, 1.0))
    }

    pub fn table(&self) -> Table {
        Table::of(SIDE, |color| self.color(color))
    }
}

// The looks. Each is a few of the steps under them, in order.

fn warm(c: Rgb) -> Rgb {
    let c = dyed(balance(c, [0.15, 0.025, -0.21]), 0.1);
    ends(c, [0.0; 3], [1.0, 0.99, 0.955])
}

fn cool(c: Rgb) -> Rgb {
    let c = balance(c, [-0.19, 0.0, 0.19]);
    ends(c, [0.0, 0.003, 0.010], [0.965, 0.985, 1.0])
}

fn golden(c: Rgb) -> Rgb {
    let c = balance(c.map(|v| bend(v, 0.12)), [0.17, 0.045, -0.17]);
    let c = tint(c, [0.014, -0.003, 0.010], [0.03, 0.010, -0.018]);
    ends(c, [0.012, 0.005, 0.010], [1.0, 0.965, 0.885])
}

fn teal(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(|v| bend(v, 0.3));
    // Green and blue lean on each other, so the two become one color and what is red is left.
    let c = [
        0.95 * r + 0.05 * g,
        0.12 * r + 0.68 * g + 0.20 * b,
        0.24 * g + 0.76 * b,
    ];
    let c = tint(dyed(c, 0.45), [-0.07, 0.02, 0.05], [0.035, 0.006, -0.045]);
    ends(c, [0.0, 0.006, 0.012], [1.0, 0.985, 0.96])
}

fn faded(c: Rgb) -> Rgb {
    let c = tint(faint(c, 0.74), [-0.01, 0.014, 0.024], [0.032, 0.014, -0.03]);
    let c = c.map(|v| bend(v, 0.14));
    ends(c, [0.090, 0.086, 0.102], [0.965, 0.95, 0.905])
}

fn bleach(c: Rgb) -> Rgb {
    let c = faint(c, 0.36).map(|v| bend(v.powf(1.06), 0.72));
    ends(c, [0.0, 0.0, 0.004], [1.0, 1.0, 0.985])
}

fn noir(c: Rgb) -> Rgb {
    let l = gray(c, [0.50, 0.42, 0.08]).powf(1.12);
    [bend(bend(l, 0.6), 0.25); 3]
}

fn soft(c: Rgb) -> Rgb {
    let l = gray(c, [0.36, 0.54, 0.10]).powf(0.90);
    ends([l; 3], [0.045; 3], [0.98; 3])
}

fn sepia(c: Rgb) -> Rgb {
    let l = bend(gray(c, [0.34, 0.56, 0.10]), 0.18);
    ends(
        [l.powf(0.80), l, l.powf(1.32)],
        [0.028, 0.018, 0.010],
        [1.0, 0.965, 0.875],
    )
}

fn vivid(c: Rgb) -> Rgb {
    dyed(c.map(|v| bend(v, 0.2).powf(0.94)), 0.55)
}

fn night(c: Rgb) -> Rgb {
    let c = faint(c, 0.5);
    let l = gray(c, SEEN);
    let moon = mix([0.50, 0.72, 1.0], [0.82, 0.91, 1.0], l * l);
    let c = std::array::from_fn(|i| (c[i] * moon[i]).powf(1.24));
    ends(c, [0.010, 0.018, 0.040], [0.95, 0.97, 1.0])
}

fn cross([r, g, b]: Rgb) -> Rgb {
    let r = bend(bend(r, 0.55), 0.15);
    let g = bend(g, 0.42).powf(0.92);
    dyed([r, g, 0.10 + (0.89 - 0.10) * b], 0.1)
}

/// How light each channel is to the eye.
const SEEN: Rgb = [0.2126, 0.7152, 0.0722];

fn gray(c: Rgb, weights: Rgb) -> f32 {
    c.iter().zip(weights).map(|(v, w)| v * w).sum()
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Contrast about the middle: none of it at `k` 0 and a full S at 1, the ends held.
fn bend(v: f32, k: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v + (v * v * (3.0 - 2.0 * v) - v) * k
}

/// Each channel lighter or darker in its middle by stops, black and white held.
fn balance(c: Rgb, stops: Rgb) -> Rgb {
    std::array::from_fn(|i| c[i].powf((-stops[i]).exp2()))
}

/// Less color, as light as it was.
fn faint(c: Rgb, k: f32) -> Rgb {
    mix([gray(c, SEEN); 3], c, k)
}

/// Deeper color, as more dye makes it: the channel that has the most stays where it is.
fn dyed(c: Rgb, k: f32) -> Rgb {
    let most = c.iter().copied().fold(1e-6, f32::max);
    let least = c.iter().copied().fold(most, f32::min);
    c.map(|v| most - (most - v) * (1.0 + k * least / most))
}

/// A color added to the darks and one to the lights, with none of either at black or at white.
fn tint(c: Rgb, dark: Rgb, light: Rgb) -> Rgb {
    let l = gray(c, SEEN).clamp(0.0, 1.0);
    // Each is 1 at its highest.
    let (low, high) = (6.75 * l * (1.0 - l) * (1.0 - l), 6.75 * l * l * (1.0 - l));
    std::array::from_fn(|i| c[i] + low * dark[i] + high * light[i])
}

/// What black and white become, and all between them with those.
fn ends(c: Rgb, black: Rgb, white: Rgb) -> Rgb {
    std::array::from_fn(|i| black[i] + (white[i] - black[i]) * c[i].clamp(0.0, 1.0))
}

/// The picture a look is shown on, as wide and as tall as a card's.
pub const CARD: (u32, u32) = (320, 180);

/// The size of one of [`pictures`].
pub const TILE: (u32, u32) = (CARD.0 / 2, CARD.1 / 2);

static SAMPLE: LazyLock<Vec<Rgb>> = LazyLock::new(|| Sample::drawn(CARD).colors);

/// The sample picture through a look.
pub fn picture(look: impl Fn(Rgb) -> Rgb) -> Image {
    image(CARD, SAMPLE.iter().map(|c| look(*c)))
}

/// The sample picture through every one of [`READY`], one under the other, each [`TILE`] large.
/// Takes tens of milliseconds: **call this on a worker.**
pub fn pictures() -> Image {
    let (width, height) = TILE;
    let across = CARD.0 as usize;
    let small = (0..(width * height) as usize).map(|i| {
        let (x, y) = (i % width as usize * 2, i / width as usize * 2);
        let four = [0, 1, across, across + 1].map(|step| SAMPLE[y * across + x + step]);
        std::array::from_fn(|c| four.iter().map(|v| v[c]).sum::<f32>() / 4.0)
    });
    let small: Vec<Rgb> = small.collect();
    let all = READY
        .iter()
        .flat_map(|look| small.iter().map(|c| look.color(*c)));
    image((width, height * READY.len() as u32), all)
}

fn image((width, height): (u32, u32), colors: impl Iterator<Item = Rgb>) -> Image {
    let bytes = colors
        .flat_map(|[r, g, b]| [r, g, b, 1.0].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
    Image {
        width,
        height,
        rgba: bytes.collect(),
    }
}

/// The sample picture while it is painted, back to front. A place in it is down from 0 to 1 and
/// across from 0 to 16/9.
struct Sample {
    width: usize,
    height: usize,
    colors: Vec<Rgb>,
}

/// The colors of someone in the picture.
struct Person {
    skin: Rgb,
    shade: Rgb,
    hair: Rgb,
    top: Rgb,
    dark: Rgb,
    /// Hair that reaches the shoulders.
    long: bool,
}

/// How far a place is outside an ellipse, below 0 inside it.
fn ellipse([x, y]: [f32; 2], [cx, cy]: [f32; 2], [rx, ry]: [f32; 2]) -> f32 {
    let away = ((x - cx) / rx).hypot((y - cy) / ry);
    (away - 1.0) * rx.min(ry)
}

/// How far a place is outside a box.
fn within([x, y]: [f32; 2], middle: f32, half: f32, [top, foot]: [f32; 2]) -> f32 {
    ((x - middle).abs() - half).max(top - y).max(y - foot)
}

fn ramp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    mix(a, b, t.clamp(0.0, 1.0))
}

fn lit(c: Rgb, times: f32) -> Rgb {
    c.map(|v| v * times)
}

impl Sample {
    fn drawn((width, height): (u32, u32)) -> Self {
        let (width, height) = (width as usize, height as usize);
        let mut on = Self {
            width,
            height,
            colors: vec![[0.0; 3]; width * height],
        };
        on.land();
        on.tree();
        let fair = Person {
            skin: [0.97, 0.79, 0.67],
            shade: [0.76, 0.50, 0.39],
            hair: [0.24, 0.13, 0.08],
            top: [0.80, 0.16, 0.15],
            dark: [0.46, 0.06, 0.09],
            long: true,
        };
        let deep = Person {
            skin: [0.60, 0.40, 0.28],
            shade: [0.31, 0.185, 0.13],
            hair: [0.07, 0.055, 0.06],
            top: [0.95, 0.74, 0.18],
            dark: [0.66, 0.42, 0.07],
            long: false,
        };
        on.person([0.80, 0.17], 1.02, &fair);
        on.person([1.27, 0.12], 1.10, &deep);
        on.shape(|[x, y]| (0.885 - y, [x * 9.0 / 16.0; 3], 1.0));
        on
    }

    /// Paint over it, by how far a place is outside what is painted, its color there and how much
    /// of what is under it it covers.
    fn shape(&mut self, of: impl Fn([f32; 2]) -> (f32, Rgb, f32)) {
        let tall = self.height as f32;
        for (i, color) in self.colors.iter_mut().enumerate() {
            let at = [i % self.width, i / self.width].map(|v| (v as f32 + 0.5) / tall);
            let (outside, paint, cover) = of(at);
            let edge = (0.5 - outside * tall).clamp(0.0, 1.0);
            *color = mix(*color, paint, edge * cover);
        }
    }

    fn land(&mut self) {
        let sky = [[0.24, 0.48, 0.84], [0.80, 0.89, 0.96]];
        self.shape(|[_, y]| (-1.0, ramp(sky[0], sky[1], y / 0.56), 1.0));
        self.shape(|at| {
            let puffs = [
                ([0.30, 0.20], [0.17, 0.055]),
                ([0.24, 0.165], [0.08, 0.06]),
                ([0.35, 0.155], [0.085, 0.075]),
            ];
            let puffs = puffs.map(|(middle, size)| ellipse(at, middle, size));
            (puffs.into_iter().fold(1.0, f32::min), [0.98; 3], 0.92)
        });
        self.shape(|[x, y]| {
            let top = 0.52 - 0.07 * (x * 2.6 + 0.6).sin() - 0.02 * (x * 6.1).sin();
            let far = ramp([0.44, 0.60, 0.66], [0.40, 0.58, 0.50], (y - top) / 0.12);
            (top - y, far, 1.0)
        });
        self.shape(|[x, y]| {
            let top = 0.62 - 0.035 * (x * 3.1 + 2.4).sin();
            let near = ramp([0.42, 0.60, 0.20], [0.16, 0.33, 0.10], (y - top) / 0.3);
            (top - y, near, 1.0)
        });
    }

    fn tree(&mut self) {
        self.shape(|at| {
            let trunk = within(at, 0.20, 0.018, [0.45, 0.74]);
            (trunk, [0.30, 0.20, 0.13], 1.0)
        });
        for (cx, cy, r, light) in [
            (0.20, 0.40, 0.125, 0.0),
            (0.13, 0.46, 0.085, -0.03),
            (0.275, 0.46, 0.08, 0.015),
            (0.17, 0.36, 0.08, 0.15),
            (0.24, 0.33, 0.06, 0.24),
        ] {
            self.shape(|[x, y]| {
                let sun = 0.5 - (y - cy) / r * 0.5 - (x - cx) / r * 0.2 + light;
                let leaves = ramp([0.07, 0.21, 0.09], [0.36, 0.56, 0.17], sun);
                (ellipse([x, y], [cx, cy], [r, r * 0.92]), leaves, 1.0)
            });
        }
    }

    /// Someone whose head starts at `top`, `tall` times the size the numbers here are in, with the
    /// light on their left.
    fn person(&mut self, [middle, top]: [f32; 2], tall: f32, is: &Person) {
        // Their own measure: 0 at the middle and at the top of the head.
        let own = |[x, y]: [f32; 2]| [(x - middle) / tall, (y - top) / tall];
        let mut part = |of: &dyn Fn([f32; 2]) -> (f32, Rgb, f32)| {
            self.shape(|at| {
                let (outside, paint, cover) = of(own(at));
                (outside * tall, paint, cover)
            });
        };
        if is.long {
            part(&|at| {
                let round = ellipse(at, [0.0, 0.20], [0.150, 0.17]);
                let fall = within(at, 0.0, 0.148, [0.18, 0.42]);
                let hair = ramp(lit(is.hair, 1.7), is.hair, at[0] / 0.32 + 0.6);
                (round.min(fall), hair, 1.0)
            });
        }
        part(&|at| {
            let cloth = ramp(is.top, is.dark, at[0] / 0.6 + 0.55);
            (ellipse(at, [0.0, 0.80], [0.30, 0.36]), cloth, 1.0)
        });
        part(&|at| {
            let neck = ramp(is.shade, lit(is.shade, 0.82), at[0] / 0.12 + 0.5);
            (within(at, 0.0, 0.058, [0.28, 0.475]), neck, 1.0)
        });
        part(&|at| {
            let collar = ellipse(at, [0.0, 0.452], [0.064, 0.036]);
            (collar, lit(is.shade, 0.93), 1.0)
        });
        let head = |at| ellipse(at, [0.0, 0.225], [0.108, 0.145]);
        part(&|at| {
            let away = 0.5 + at[0] / 0.108 * 0.42 + (at[1] - 0.2) / 0.145 * 0.16;
            let skin = ramp(is.skin, is.shade, away.clamp(0.0, 1.0).powf(1.4));
            (head(at), skin, 1.0)
        });
        part(&|at| {
            let [x, y] = [(at[0] + 0.055) / 0.035, (at[1] - 0.265) / 0.030];
            let [r, g, b] = is.skin;
            let blood = [(r * 1.03).min(1.0), g * 0.86, b * 0.84];
            (head(at), blood, 0.28 * (-(x * x + y * y)).exp())
        });
        part(&|at| {
            let round = ellipse(at, [0.0, 0.185], [0.122, 0.135]);
            let face = ellipse(at, [-0.012, 0.285], [0.112, 0.135]);
            let shine = lit(is.hair, 1.9).map(|v| v + 0.03);
            let hair = ramp(shine, is.hair, at[0] / 0.24 + 0.55);
            (round.max(-face), hair, 1.0)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colors of a grid `side` along, none of them an entry of a table.
    fn colors(side: usize) -> impl Iterator<Item = Rgb> {
        let part = move |i: usize| (i as f32 + 0.37) / side as f32;
        (0..side.pow(3)).map(move |i| [i % side, i / side % side, i / side / side].map(part))
    }

    fn apart(a: Rgb, b: Rgb) -> f32 {
        let each = a.iter().zip(b).map(|(a, b)| (a - b).abs());
        each.fold(0.0, f32::max)
    }

    /// Where a color is round the wheel, in degrees, and how far it is from gray.
    fn hue([r, g, b]: Rgb) -> (f32, f32) {
        let (across, up) = (r - f32::midpoint(g, b), 0.75_f32.sqrt() * (g - b));
        (up.atan2(across).to_degrees(), across.hypot(up))
    }

    #[test]
    fn every_look_has_a_key_and_a_name_of_its_own() {
        for (i, look) in READY.iter().enumerate() {
            assert_eq!(find(look.key), Some(i));
            assert!(READY[..i].iter().all(|other| other.name != look.name));
        }
        assert_eq!(find("file"), None);
    }

    /// A gray ramp rises all the way in every channel, from near black to near white.
    #[test]
    fn grays_rise_from_black_to_white() {
        for look in READY {
            let ramp: Vec<Rgb> = (0..=255)
                .map(|i| look.color([i as f32 / 255.0; 3]))
                .collect();
            for (at, two) in ramp.windows(2).enumerate() {
                let rises = (0..3).all(|c| two[1][c] >= two[0][c]);
                assert!(rises, "{} falls at {at}: {two:?}", look.name);
            }
            assert!(ramp[0].iter().all(|v| *v < 0.11), "{}", look.name);
            let white = ramp[255].iter().copied().fold(0.0, f32::max);
            assert!(white > 0.95, "{}: {white}", look.name);
        }
    }

    /// Round the wheel no color comes out before the one it follows, where a look has more than one
    /// color in it.
    #[test]
    fn no_hue_passes_another() {
        for look in READY {
            if ["noir", "soft", "sepia", "night"].contains(&look.key) {
                continue;
            }
            for (pale, light) in [(0.0, 1.0), (0.4, 1.0), (0.2, 0.6), (0.0, 0.3)] {
                let at = |degree: i32| {
                    let color = [0.0, 4.0, 2.0].map(|turn: f32| {
                        let round = (degree as f32 / 60.0 + turn).rem_euclid(6.0);
                        let pure = ((round - 3.0).abs() - 1.0).clamp(0.0, 1.0);
                        (pale + (1.0 - pale) * pure) * light
                    });
                    hue(look.color(color)).0
                };
                for degree in 0..360 {
                    let on = (at(degree + 1) - at(degree) + 180.0).rem_euclid(360.0) - 180.0;
                    assert!(on > -0.3, "{} at {degree}: {on}", look.name);
                }
            }
        }
    }

    /// A step of one level in never comes out as more than two.
    #[test]
    fn none_is_so_steep_that_it_bands() {
        let step = 1.0 / 255.0;
        for look in READY {
            for color in colors(16) {
                for c in 0..3 {
                    let mut next = color;
                    next[c] = (next[c] + step).min(1.0);
                    let far = apart(look.color(color), look.color(next)) / step;
                    assert!(far < 2.0, "{} at {color:?}: {far}", look.name);
                }
            }
        }
    }

    #[test]
    fn a_table_is_its_look() {
        for look in READY {
            let table = look.table();
            for color in colors(21) {
                let off = apart(table.look(color), look.color(color)) * 255.0;
                assert!(off < 2.0, "{} at {color:?}: {off}", look.name);
            }
        }
    }

    /// The picture has in it what a look has to be good for: skin, sky, leaves and every gray.
    #[test]
    fn the_sample_has_skin_and_sky_and_leaves_and_grays() {
        let image = picture(|color| color);
        assert_eq!((image.width, image.height), CARD);
        let at = |x: f32, y: f32| {
            let (x, y) = (x * CARD.0 as f32, y * CARD.1 as f32);
            let from = (y as u32 * CARD.0 + x as u32) as usize * 4;
            [0, 1, 2].map(|c| i32::from(image.rgba[from + c]))
        };
        let [r, g, b] = at(0.44, 0.42);
        assert!(
            r > g + 25 && g > b + 15 && r > 200,
            "light skin: {r} {g} {b}"
        );
        let [r, g, b] = at(0.70, 0.42);
        assert!(
            r > g + 25 && g > b + 15 && r < 170,
            "dark skin: {r} {g} {b}"
        );
        let [r, g, b] = at(0.95, 0.05);
        assert!(b > g + 40 && g > r + 40, "sky: {r} {g} {b}");
        let [r, g, b] = at(0.10, 0.45);
        assert!(g > r + 20 && r > b, "leaves: {r} {g} {b}");
        for x in 0..320 {
            let [r, g, b] = at((x as f32 + 0.5) / 320.0, 0.95);
            assert!(r == g && g == b && (r - x * 255 / 320).abs() <= 1);
        }
    }

    /// The tiles are in the order of the looks, each what its look does.
    #[test]
    fn the_pictures_are_the_looks_in_order() {
        let all = pictures();
        assert_eq!(
            (all.width, all.height),
            (TILE.0, TILE.1 * READY.len() as u32)
        );
        for (i, look) in READY.iter().enumerate() {
            // The white end of the grays.
            let (x, y) = (TILE.0 - 1, TILE.1 * (i as u32 + 1) - 2);
            let from = ((y * TILE.0 + x) * 4) as usize;
            let white = look.color([1.0; 3]).map(|v| (v * 255.0).round() as i32);
            let near = (0..3).all(|c| (i32::from(all.rgba[from + c]) - white[c]).abs() < 4);
            assert!(near, "{}", look.name);
        }
    }
}

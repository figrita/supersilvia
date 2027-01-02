// SPDX-License-Identifier: AGPL-3.0-or-later

//! How far one picture is from another, whatever a camera did between them: near nothing for the
//! same thing a moment later, and near one for something else.
//!
//! **What moved as a whole is taken out**, by where it moved to, and so is how much brighter it all
//! got. What is left is measured part by part, each of which may have gone a little further than the
//! rest: what is near a camera that moves does.
//!
//! **It is how far most of the picture is.** Words that come up over it, or somebody who walks
//! through it, leave the rest as it was.

use std::ops::Range;

/// The longer side of the pictures as they are compared, and the least of the other.
const SIDE: usize = 64;
const LEAST: usize = 16;

/// The side of the parts of one that move by themselves, and how much further they may.
const BLOCK: usize = 8;
const FURTHER: Way = (2, 2);

/// Gray levels that are no difference in a picture that is all one.
const SOFT: f32 = 3.0;

/// Nearer than this is as good as the same, and what moved is not looked for.
const SAME: f32 = 0.1;

/// Gray levels are counted in quarters.
const FINE: f32 = 4.0;

/// A plane of a picture, less its mean.
struct Plane {
    wide: usize,
    tall: usize,
    at: Vec<i16>,
}

/// How far to the right and down.
type Way = (i32, i32);

impl Plane {
    /// The part of this plane and of another of its size that is the same place once that one has
    /// moved by `way`: across, and down.
    fn over(&self, way: Way) -> [Range<usize>; 2] {
        [(way.0, self.wide), (way.1, self.tall)].map(|(by, size)| {
            let size = size as i32;
            ((-by).max(0) as usize)..((size - by).clamp(0, size) as usize)
        })
    }

    /// How far it is from `was` with each of its places taken from `way` further on in that, summed
    /// over this part of it, all of which that has.
    fn apart(&self, was: &Self, (way, lit): (Way, Lit), [across, down]: [Range<usize>; 2]) -> u32 {
        let mut sum = 0;
        for y in down {
            let here = &self.at[y * self.wide..][across.clone()];
            let there = (y as i32 + way.1) as usize * self.wide;
            let there = &was.at[there + (across.start as i32 + way.0) as usize..][..here.len()];
            let row = here.iter().zip(there);
            let far =
                row.map(|(a, b)| u32::from((a - b - lit.brighter).unsigned_abs().min(lit.most)));
            sum += far.sum::<u32>();
        }
        sum
    }

    /// Of these ways, the one it is nearest to `was` by, for each place they share.
    fn nearest(&self, was: &Self, ways: impl Iterator<Item = Way>, lit: Lit) -> Way {
        let mut best = (f32::INFINITY, (0, 0));
        for way in ways {
            let part = self.over(way);
            let places = part[0].len() * part[1].len();
            let far = self.apart(was, (way, lit), part) as f32 / places.max(1) as f32;
            if far < best.0 {
                best = (far, way);
            }
        }
        best.1
    }
}

/// How two pictures are held against each other: how much brighter the later one is all over, and
/// the most that any place counts for.
#[derive(Clone, Copy)]
struct Lit {
    brighter: i16,
    most: u16,
}

/// Neither.
const PLAIN: Lit = Lit {
    brighter: 0,
    most: u16::MAX,
};

/// Every way within so far across and down.
fn ways((x, y): Way) -> impl Iterator<Item = Way> {
    (-y..=y).flat_map(move |dy| (-x..=x).map(move |dx| (dx, dy)))
}

/// A picture, small enough to be held against others in a tenth of a thousandth of a second.
pub(super) struct Small {
    whole: Plane,
    half: Plane,
    mean: f32,
    /// How far its places are from their mean, on average.
    spread: f32,
}

impl Small {
    /// One of this width and height, from its gray levels row by row.
    pub(super) fn of(gray: &[u8], (width, height): (usize, usize)) -> Self {
        let longer = width.max(height).max(1);
        let size = [width, height].map(|s| (s * SIDE / longer).clamp(LEAST, SIDE) & !3);
        let part = |i: usize, of: usize, all: usize| {
            let from = i * all / of;
            from..((i + 1) * all / of).max(from + 1).min(all)
        };
        let mut at = Vec::with_capacity(size[0] * size[1]);
        for y in 0..size[1] {
            for x in 0..size[0] {
                let across = part(x, size[0], width);
                let down = part(y, size[1], height);
                let many = across.len() * down.len();
                let rows = down.map(|y| &gray[y * width..][across.clone()]);
                let sum: u32 = rows.flatten().map(|g| u32::from(*g)).sum();
                at.push(sum as f32 / many as f32);
            }
        }
        let mean = at.iter().sum::<f32>() / at.len() as f32;
        let spread = at.iter().map(|g| (g - mean).abs()).sum::<f32>() / at.len() as f32;
        let at: Vec<i16> = at
            .iter()
            .map(|g| ((g - mean) * FINE).round() as i16)
            .collect();
        let whole = Plane {
            wide: size[0],
            tall: size[1],
            at,
        };
        let (wide, tall) = (size[0] / 2, size[1] / 2);
        let half = (0..tall * wide).map(|i| {
            let from = (i / wide * 2) * size[0] + i % wide * 2;
            let four = [0, 1, size[0], size[0] + 1].map(|by| whole.at[from + by]);
            four.iter().sum::<i16>() / 4
        });
        let half = Plane {
            wide,
            tall,
            at: half.collect(),
        };
        Self {
            whole,
            half,
            mean,
            spread,
        }
    }

    /// How far it is from the picture that `was`.
    pub(super) fn far_from(&self, was: &Self) -> f32 {
        let level = (self.mean - was.mean).abs() / (20.0 + 12.0 * (self.spread + was.spread));
        let whole = &self.whole;
        let still = whole.apart(&was.whole, ((0, 0), PLAIN), whole.over((0, 0)));
        let still = still as f32 / (whole.at.len() as f32 * FINE * (self.spread + SOFT));
        if still.max(level) < SAME {
            return still.max(level);
        }
        // In the same light, with what stands out counted for no more than the rest: words that come
        // up over a picture leave most of it as it was.
        let brighter = (was.mean - self.mean) * FINE;
        let most = (self.spread.min(was.spread) + SOFT) * FINE;
        let same = Lit {
            brighter: brighter.round() as i16,
            most: most as u16,
        };
        let same = self.left(was, self.way(was, same), (1.0, brighter));
        if same < SAME {
            return same;
        }
        // And in another.
        let way = self.way(was, PLAIN);
        same.min(self.left(was, way, self.light(was, way)).max(level))
    }

    /// Which way `was` has moved as a whole to be nearest to this.
    fn way(&self, was: &Self, lit: Lit) -> Way {
        let reach = [self.half.wide, self.half.tall].map(|s| s as i32 / 3);
        let way = self
            .half
            .nearest(&was.half, ways((reach[0], reach[1])), lit);
        let near = ways((1, 1)).map(|by| (way.0 * 2 + by.0, way.1 * 2 + by.1));
        self.whole.nearest(&was.whole, near, lit)
    }

    /// The places of this picture that were in what `was` too, before it moved by `way`, each with
    /// what they were and are.
    fn pairs(&self, was: &Self, way: Way) -> impl Iterator<Item = (f32, f32)> + Clone {
        let (now, then) = (&self.whole, &was.whole);
        let [across, down] = now.over(way);
        down.flat_map(move |y| {
            let here = &now.at[y * now.wide..][across.clone()];
            let from = (y as i32 + way.1) as usize * now.wide;
            let there = &then.at[from + (across.start as i32 + way.0) as usize..];
            let row = there.iter().zip(here);
            row.map(|(a, b)| (f32::from(*a), f32::from(*b)))
        })
    }

    /// How many times as strong what `was` has become, and how much brighter.
    fn light(&self, was: &Self, way: Way) -> (f32, f32) {
        let pairs = self.pairs(was, way);
        let many = pairs.clone().count().max(1) as f32;
        let sums = pairs
            .clone()
            .fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
        let mean = (sums.0 / many, sums.1 / many);
        let (mut both, mut own) = (0.0, 0.0);
        for (a, b) in pairs {
            both += (a - mean.0) * (b - mean.1);
            own += (a - mean.0) * (a - mean.0);
        }
        let gain = if own / many < FINE {
            1.0
        } else {
            (both / own).clamp(0.2, 5.0)
        };
        (gain, mean.1 - mean.0 * gain)
    }

    /// What is left of the difference once what `was` has moved by `way` and has the light it has
    /// now: each part of it a little further on or back, as what is near and what is far do.
    fn left(&self, was: &Self, way: Way, (gain, brighter): (f32, f32)) -> f32 {
        let (now, then) = (&self.whole, &was.whole);
        let [across, down] = now.over(way);
        let lit = |a: &i16| (f32::from(*a) * gain + brighter).round() as i16;
        let lit = Plane {
            wide: then.wide,
            tall: then.tall,
            at: then.at.iter().map(lit).collect(),
        };
        let (mut sum, mut places, mut each) = (0.0, 0.0, Vec::new());
        for y in down.clone().step_by(BLOCK) {
            for x in across.clone().step_by(BLOCK) {
                let part = [x..(x + BLOCK).min(across.end), y..(y + BLOCK).min(down.end)];
                let inside = |way: Way| {
                    let [x, y] = [(&part[0], way.0, now.wide), (&part[1], way.1, now.tall)].map(
                        |(p, by, size)| {
                            p.start as i32 + by >= 0 && p.end as i32 + by <= size as i32
                        },
                    );
                    x && y
                };
                let near = ways(FURTHER).map(|by| (way.0 + by.0, way.1 + by.1));
                let near = near.filter(|way| inside(*way));
                let far = near
                    .map(|way| now.apart(&lit, (way, PLAIN), part.clone()))
                    .min();
                let (far, many) = (
                    far.unwrap_or(0) as f32,
                    (part[0].len() * part[1].len()) as f32,
                );
                sum += far;
                places += many;
                each.push(far / many);
            }
        }
        each.sort_by(f32::total_cmp);
        let middle = each.get(each.len() / 2).copied().unwrap_or(0.0);
        (sum / places.max(1.0)).min(middle * 1.5) / FINE / (self.spread + SOFT)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const SIZE: (usize, usize) = (160, 90);

    /// Something to look at, another for every number: how bright it is at a place of a wall that has
    /// no end.
    pub fn wall(number: u32) -> impl Fn(f32, f32) -> f32 {
        let mut seed = number.wrapping_mul(2_654_435_761).wrapping_add(12345);
        let mut next = move || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16 & 0x7fff) as f32 / 32768.0
        };
        // Waves of 25 to 160 pixels, each its own way.
        let waves: Vec<[f32; 3]> = (0..6)
            .map(|_| {
                let (long, way) = (25.0 + 135.0 * next(), next() * std::f32::consts::TAU);
                let each = std::f32::consts::TAU / long;
                [each * way.cos(), each * way.sin(), next() * 7.0]
            })
            .collect();
        move |x, y| {
            let sum: f32 = (waves.iter())
                .map(|[a, b, c]| (a * x + b * y + c).sin())
                .sum();
            (128.0 + sum * 35.0).clamp(0.0, 255.0)
        }
    }

    /// What a camera sees of one that has gone so far to the right and down.
    pub fn seen(wall: &impl Fn(f32, f32) -> f32, by: (f32, f32)) -> Vec<u8> {
        picture(|x, y| wall(x + by.0, y + by.1))
    }

    pub fn picture(at: impl Fn(f32, f32) -> f32) -> Vec<u8> {
        let places = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x as f32, y as f32)));
        places.map(|(x, y)| at(x, y).round() as u8).collect()
    }

    fn far(was: &[u8], is: &[u8]) -> f32 {
        Small::of(is, SIZE).far_from(&Small::of(was, SIZE))
    }

    /// A camera that turns a tenth of the picture at once, a lamp that goes on or down, and words
    /// over a sixth of it leave it what it was.
    #[test]
    fn the_same_thing_is_near_whatever_the_camera_does() {
        for number in 0..8 {
            let wall = wall(number);
            let was = seen(&wall, (0.0, 0.0));
            assert_eq!(far(&was, &was), 0.0);
            for by in [(15.0, 0.0), (-15.0, 5.0), (3.0, -9.0)] {
                let far = far(&was, &seen(&wall, by));
                assert!(far < 0.1, "{number} moved by {by:?}: {far}");
            }
            for (gain, more) in [(0.7, 0.0), (0.7, 70.0), (0.5, 60.0)] {
                let lit = picture(|x, y| wall(x, y) * gain + more);
                let far = far(&was, &lit);
                assert!(far < 0.2, "{number} times {gain} and {more}: {far}");
            }
            let words = |x: f32, y: f32| (30.0..130.0).contains(&x) && (60.0..84.0).contains(&y);
            let titled = picture(|x, y| if words(x, y) { 255.0 } else { wall(x, y) });
            let far = far(&was, &titled);
            assert!(far < 0.13, "words over {number}: {far}");
        }
    }

    #[test]
    fn something_else_is_far() {
        for number in 0..8 {
            let [was, is] = [number, number + 1].map(|n| seen(&wall(n), (0.0, 0.0)));
            let far = far(&was, &is);
            assert!(far > 0.3, "{number}: {far}");
        }
        // Nothing but a hundred levels between them, of the twenty that count for one.
        let [dark, light] = [80.0, 180.0].map(|level| picture(|_, _| level));
        assert_eq!(far(&dark, &light), 5.0);
        assert_eq!(far(&light, &dark), 5.0);
    }
}

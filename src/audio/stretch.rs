// SPDX-License-Identifier: AGPL-3.0-or-later

//! A piece of sound at another speed, at the pitch it was recorded.
//!
//! It is laid down in **grains**, each a short piece of the source as it was recorded, half over
//! the one before it. Going faster, the grains are taken from farther apart than they are laid,
//! and slower from nearer. Where a grain is taken from gives a little either way, to where it goes
//! on best from what the last one was doing, so a voice stays whole and a note does not beat with
//! itself (Verhelst and Roucos, *Waveform Similarity Overlap-Add*, 1993).
//!
//! **Where the grains are taken from is worked out once, for the whole of a clip** ([`Grains`]),
//! since each depends on the one before it. The clip is then the same however it is come to: played,
//! jumped into or rendered.

use super::tape::Stereo;

/// Samples from one grain to the next, 25 ms, and half of how long one is.
pub const HOP: usize = 1200;

/// How far a grain may be taken from beside where it belongs: a whole period of a low voice from
/// one end to the other.
pub const GIVES: i64 = 600;

/// How much of the source is looked through for the next grain.
pub const AROUND: usize = HOP + 2 * GIVES as usize + 1;

/// What the likeness of two pieces is first looked for at: every so many samples.
const COARSE: usize = 4;

/// How far into its first grain the player in this `place` begins, so that many begun at one moment do
/// not all look for their next at one moment too. The first is read where the playing is, so how long
/// it lasts is not heard. By the golden ratio, which spreads any number of places in a row evenly.
pub const fn apart(place: u64) -> usize {
    let share = place.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    ((share * HOP as u64) >> 32) as usize
}

/// Reads a source: `len` samples from this one on, silent outside it.
pub type Read<'a> = &'a dyn Fn(i64, usize) -> Vec<Stereo>;

/// Where in its source each grain of a clip is taken from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grains {
    /// The first sample of each. Backwards, of the source read from its end.
    from: Vec<i64>,
    backwards: bool,
}

impl Grains {
    /// Work them out for `len` samples of a clip that begins on sample `from` of its source and
    /// goes `speed` of its samples to one, backwards where that is negative. Reads all the clip
    /// plays, so it is a worker's.
    pub fn plan(read: Read<'_>, from: f64, speed: f64, len: usize) -> Self {
        let backwards = speed < 0.0;
        let speed = speed.abs();
        let read = |at: i64, len: usize| turned(read, backwards, at, len);
        let start = if backwards { -from } else { from };
        let belongs = |k: usize| (start + (k * HOP) as f64 * speed).round() as i64;
        let grains = len.div_ceil(HOP) + 1;
        let mut out = Vec::with_capacity(grains);
        out.push(belongs(0));
        for k in 1..grains {
            // What the last grain would have gone on to.
            let goes_on = mono(&read(out[k - 1] + HOP as i64, HOP));
            let low = belongs(k) - GIVES;
            let around = mono(&read(low, AROUND));
            out.push(low + likest(&goes_on, &around) as i64);
        }
        Self {
            from: out,
            backwards,
        }
    }

    /// `len` samples of the clip from its `at`th.
    pub fn read(&self, read: Read<'_>, at: usize, len: usize) -> Vec<Stereo> {
        let read = |at: i64, len: usize| turned(read, self.backwards, at, len);
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let n = at + out.len();
            let (k, into) = (n / HOP, n % HOP);
            let run = (HOP - into).min(len - out.len());
            let Some(from) = self.from.get(k) else {
                out.resize(len, [0.0; 2]);
                break;
            };
            let comes = read(from + into as i64, run);
            // The first has nothing before it and is there whole.
            let Some(last) = k.checked_sub(1).map(|k| self.from[k]) else {
                out.extend(comes);
                continue;
            };
            let goes = read(last + (HOP + into) as i64, run);
            let fades = comes.iter().zip(&goes).enumerate().map(|(i, (a, b))| {
                let across = (into + i) as f32 / HOP as f32;
                let comes_in = (across * std::f32::consts::FRAC_PI_2).sin().powi(2);
                [0, 1].map(|side| a[side] * comes_in + b[side] * (1.0 - comes_in))
            });
            out.extend(fades);
        }
        out
    }
}

/// A source read forwards, or from its end: sample `i` is then the one `i` before its start.
fn turned(read: Read<'_>, backwards: bool, at: i64, len: usize) -> Vec<Stereo> {
    if !backwards {
        return read(at, len);
    }
    let mut out = read(-(at + len as i64 - 1), len);
    out.reverse();
    out
}

/// Both sides as one, silent past the end of `samples`.
fn mono<const N: usize>(samples: &[Stereo]) -> [f32; N] {
    std::array::from_fn(|i| samples.get(i).map_or(0.0, |[l, r]| l + r))
}

/// Where in `around` the piece most like `piece` begins, the middle where none is. It allocates
/// nothing, so a sound that is played as it is made asks it too.
pub fn likest(piece: &[f32; HOP], around: &[f32; AROUND]) -> usize {
    fn coarse<const N: usize>(samples: &[f32]) -> [f32; N] {
        let groups = samples.as_chunks::<COARSE>().0;
        std::array::from_fn(|i| groups[i].iter().sum())
    }
    let places = AROUND - HOP;
    let small: [f32; HOP / COARSE] = coarse(piece);
    let wide: [f32; AROUND / COARSE] = coarse(around);
    let near = best(
        &small,
        &wide,
        0..=wide.len() - small.len(),
        places / 2 / COARSE,
    ) * COARSE;
    let around_it = near.saturating_sub(COARSE)..=(near + COARSE).min(places);
    best(piece, around, around_it, near)
}

/// Of these places in `around`, where it is most like `piece`: `first` where no other is more.
fn best(
    piece: &[f32],
    around: &[f32],
    places: std::ops::RangeInclusive<usize>,
    first: usize,
) -> usize {
    let like = |at: usize| {
        let around = &around[at..at + piece.len()];
        let (both, own) = (product(piece, around), product(around, around));
        if own > 1e-6 { both / own.sqrt() } else { 0.0 }
    };
    let mut found = (first, like(first));
    for at in places {
        let score = like(at);
        if score > found.1 + 1e-6 {
            found = (at, score);
        }
    }
    found.0
}

/// Each sample of one times the same of the other, summed. It adds up eight sums side by side, which a
/// processor does several at once, as many sounds may each ask for a grain in the same moment.
fn product(a: &[f32], b: &[f32]) -> f32 {
    let (eights, rest) = a.as_chunks::<8>();
    let (others, past) = b.as_chunks::<8>();
    let mut sums = [0.0f32; 8];
    for (a, b) in eights.iter().zip(others) {
        for (i, sum) in sums.iter_mut().enumerate() {
            *sum += a[i] * b[i];
        }
    }
    let over: f32 = rest.iter().zip(past).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f32>() + over
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 48_000.0;

    /// Two notes, one a side.
    fn notes(i: i64) -> Stereo {
        let at = i as f64 / RATE;
        [
            (0.5 * (TAU * 220.0 * at).sin()) as f32,
            (0.5 * (TAU * 330.0 * at).sin()) as f32,
        ]
    }

    fn played(source: &dyn Fn(i64) -> Stereo, from: f64, speed: f64, len: usize) -> Vec<Stereo> {
        let read = |at: i64, len: usize| (at..at + len as i64).map(source).collect::<Vec<_>>();
        Grains::plan(&read, from, speed, len).read(&read, 0, len)
    }

    /// How often one side crosses from under zero to over it, a second.
    fn pitch(samples: &[Stereo], side: usize) -> f64 {
        let ups = samples
            .windows(2)
            .filter(|w| w[0][side] < 0.0 && w[1][side] >= 0.0);
        ups.count() as f64 / (samples.len() as f64 / RATE)
    }

    #[test]
    fn at_its_own_speed_it_is_as_it_was_recorded() {
        let mut noise = 5u32;
        let hiss: Vec<Stereo> = (0..60_000)
            .map(|_| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [(noise >> 16) as f32 / 65536.0 - 0.5, 0.25]
            })
            .collect();
        let source = |i: i64| hiss.get(i as usize).copied().unwrap_or_default();
        for (a, b) in played(&source, 5000.0, 1.0, 30_000)
            .iter()
            .zip(&hiss[5000..])
        {
            assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6);
        }
    }

    #[test]
    fn a_note_keeps_its_pitch_and_its_loudness_at_any_speed() {
        for speed in [0.25, 0.5, 0.8, 1.3, 2.0, 3.7, -1.0, -1.6] {
            let out = played(&notes, 480_000.0, speed, 96_000);
            for (side, hertz) in [(0, 220.0), (1, 330.0)] {
                let heard = pitch(&out, side);
                assert!((heard - hertz).abs() < 2.0, "{speed}: {heard} for {hertz}");
            }
            for piece in out.chunks(2400) {
                let power: f32 = piece.iter().map(|s| s[0] * s[0]).sum();
                let loud = (power / piece.len() as f32).sqrt();
                assert!((loud - 0.3536).abs() < 0.03, "{speed}: {loud}");
            }
        }
    }

    #[test]
    fn a_sound_is_where_the_speed_puts_it() {
        // A burst two seconds in, at twice the speed: one second in.
        let source = |i: i64| {
            let on = (96_000..100_800).contains(&i);
            if on { notes(i) } else { [0.0; 2] }
        };
        let out = played(&source, 0.0, 2.0, 96_000);
        let loud = |s: &Stereo| s[0].abs() > 0.1;
        let (first, last) = (out.iter().position(loud), out.iter().rposition(loud));
        let (first, last) = (first.expect("it is heard"), last.expect("it is heard"));
        assert!((first as f64 - 48_000.0).abs() < 1500.0, "{first}");
        assert!((last as f64 - 50_400.0).abs() < 2400.0, "{last}");
    }

    #[test]
    fn players_side_by_side_look_for_their_grains_apart() {
        // Of any sixteen places in a row, no more than two within one of the engine's blocks.
        for first in 0..200 {
            let mut at: Vec<usize> = (first..first + 16).map(apart).collect();
            at.sort_unstable();
            assert!(at[15] < HOP);
            assert!(at.windows(3).all(|w| w[2] - w[0] >= 64), "{first}: {at:?}");
        }
    }

    #[test]
    fn a_clip_is_the_same_however_it_is_come_to() {
        let read = |at: i64, len: usize| (at..at + len as i64).map(notes).collect::<Vec<_>>();
        let grains = Grains::plan(&read, 1000.0, 1.4, 48_000);
        let whole = grains.read(&read, 0, 48_000);
        let mut at = 0;
        for len in [1, 799, 800, 1201, 5000, 17, 9000].into_iter().cycle() {
            if at + len > whole.len() {
                break;
            }
            assert_eq!(grains.read(&read, at, len), whole[at..at + len]);
            at += len;
        }
        assert!(at > 30_000);
    }
}

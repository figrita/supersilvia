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
const HOP: usize = 1200;

/// How far a grain may be taken from beside where it belongs: a whole period of a low voice from
/// one end to the other.
const GIVES: i64 = 600;

/// What the likeness of two pieces is first looked for at: every so many samples.
const COARSE: usize = 4;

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
    /// goes `speed` of its samples to one, backwards where that is negative. Where its speed moves
    /// it is 1 or -1, and `gone` says how many samples of the source the first so many are. Reads
    /// all the clip plays, so it is a worker's.
    pub fn plan(
        read: Read<'_>,
        from: f64,
        speed: f64,
        gone: Option<&dyn Fn(f64) -> f64>,
        len: usize,
    ) -> Self {
        let backwards = speed < 0.0;
        let speed = speed.abs();
        let read = |at: i64, len: usize| turned(read, backwards, at, len);
        let start = if backwards { -from } else { from };
        let belongs = |k: usize| {
            let at = (k * HOP) as f64;
            let into = match gone {
                None => at * speed,
                Some(_) if k == 0 => 0.0,
                // Its middle, which is loudest, on the moment it is heard at.
                Some(gone) => gone(at + HOP as f64) - HOP as f64,
            };
            (start + into).round() as i64
        };
        let grains = len.div_ceil(HOP) + 1;
        let mut out = Vec::with_capacity(grains);
        out.push(belongs(0));
        for k in 1..grains {
            // What the last grain would have gone on to.
            let goes_on = mono(&read(out[k - 1] + HOP as i64, HOP));
            let low = belongs(k) - GIVES;
            let around = mono(&read(low, HOP + 2 * GIVES as usize + 1));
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

fn mono(samples: &[Stereo]) -> Vec<f32> {
    samples.iter().map(|[l, r]| l + r).collect()
}

/// Where in `around` the piece most like `piece` begins, the middle where none is.
fn likest(piece: &[f32], around: &[f32]) -> usize {
    let places = around.len() - piece.len();
    let coarse = |samples: &[f32]| -> Vec<f32> {
        let groups = samples.as_chunks::<COARSE>().0;
        groups.iter().map(|g| g.iter().sum::<f32>()).collect()
    };
    let (small, wide) = (coarse(piece), coarse(around));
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
        let (mut both, mut own) = (0.0f32, 0.0f32);
        for (a, b) in piece.iter().zip(&around[at..]) {
            both += a * b;
            own += b * b;
        }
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
        Grains::plan(&read, from, speed, None, len).read(&read, 0, len)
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
    fn a_clip_is_the_same_however_it_is_come_to() {
        let read = |at: i64, len: usize| (at..at + len as i64).map(notes).collect::<Vec<_>>();
        let grains = Grains::plan(&read, 1000.0, 1.4, None, 48_000);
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

// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stretches of a sound that go round: how well each does, and where to cut it.
//!
//! **A loop is good where the sound itself goes round.** What comes after its end is heard to be like
//! what comes after its start, and what led into the one is like what led into the other: then going back
//! is what the band did anyway.

use super::bars::Like;
use super::hear::{HOP, Heard, ONSETS};
use crate::audio::track::RATE;

/// How many of one length are offered.
pub const MOST: usize = 8;

/// The beats of a sound, by what they are like. One that is a loop already goes on at its end as it
/// began.
#[derive(Debug, Clone, Copy)]
pub struct Beats<'a> {
    pub likes: &'a [Like],
    pub at: &'a [f64],
    pub is_loop: bool,
}

/// A stretch of whole bars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    /// The beat it begins on, and the one it ends before.
    pub from: usize,
    pub to: usize,
    /// How well it goes round, 0 to 1.
    pub fits: f32,
}

/// The best loops `bars` long, the best first, each something else than those before it. `runs` are
/// bars that follow one another: the beats they begin on, and then where the last one ends.
pub fn find(beats: Beats<'_>, runs: &[Vec<usize>], bars: usize) -> Vec<Candidate> {
    let loud = {
        let mut levels: Vec<f32> = beats.likes.iter().map(|l| l.level).collect();
        levels.sort_by(f32::total_cmp);
        levels.get(levels.len() * 3 / 4).copied().unwrap_or(0.0)
    };
    let mut all: Vec<Candidate> = (runs.iter())
        .flat_map(|run| run.iter().zip(run.iter().skip(bars)))
        .filter_map(|(&from, &to)| weigh(beats, from, to, loud))
        .collect();
    all.sort_by(|a, b| b.fits.total_cmp(&a.fits));
    let mut out: Vec<Candidate> = Vec::new();
    while out.len() < MOST {
        // What is nearly one that is offered already comes after what is not.
        let worth = |c: &Candidate| {
            let same = out.iter().map(|o| same(beats, c, o)).fold(0.0, f32::max);
            c.fits - 0.5 * ((same - 0.8) / 0.2).clamp(0.0, 1.0)
        };
        let next = all
            .iter()
            .filter(|c| out.iter().all(|o| c.from != o.from))
            .max_by(|a, b| worth(a).total_cmp(&worth(b)));
        let Some(&next) = next else {
            break;
        };
        out.push(next);
    }
    // They are offered by how well they go round, which is what is said of each.
    out.sort_by(|a, b| b.fits.total_cmp(&a.fits));
    out
}

fn weigh(beats: Beats<'_>, from: usize, to: usize, loud: f32) -> Option<Candidate> {
    let long = to - from;
    let here = beats.likes.get(from..to)?;
    let seam = long.min(8);
    // What follows the end against what follows the start, and what leads into each.
    let after = alike(beats, from..from + seam, to);
    let before = if beats.is_loop && from == 0 {
        // What leads into its beginning is its own end.
        alike(
            beats,
            to.saturating_sub(4)..to,
            beats.likes.len().saturating_sub(4),
        )
    } else {
        alike(beats, from.saturating_sub(4)..from, to - from.min(4))
    };
    let sides = match (after, before) {
        (Some(a), Some(b)) => 0.6 * a + 0.4 * b,
        // The song ends with it: what led in is all there is to go by.
        (Some(one), None) | (None, Some(one)) => one * 0.97,
        (None, None) => 0.75,
    };
    // A bar that is longer than the others is heard at every turn.
    let gaps: Vec<f64> = beats.at[from..=to.min(beats.at.len() - 1)]
        .windows(2)
        .map(|w| w[1] - w[0])
        .collect();
    let mean = gaps.iter().sum::<f64>() / gaps.len().max(1) as f64;
    let wander = gaps
        .iter()
        .map(|g| (g / mean - 1.0).abs())
        .fold(0.0, f64::max) as f32;
    let level = here.iter().map(|l| l.level).sum::<f32>() / long as f32;
    let quiet = (level / loud.max(1e-9)).sqrt().min(1.0);
    let fits = sides - (wander - 0.02).max(0.0) * 2.0 - 0.25 * (0.5 - quiet).max(0.0);
    Some(Candidate {
        from,
        to,
        fits: fits.clamp(0.0, 1.0),
    })
}

/// How alike the beats of `range` are to as many from `other` on, or `None` where there are none.
fn alike(beats: Beats<'_>, range: std::ops::Range<usize>, other: usize) -> Option<f32> {
    let n = beats.likes.len();
    let (mut sum, mut of) = (0.0, 0.0);
    for (k, i) in range.enumerate() {
        let (i, to) = if beats.is_loop {
            (i % n, (other + k) % n)
        } else {
            (i, other + k)
        };
        if let (Some(a), Some(b)) = (beats.likes.get(i), beats.likes.get(to)) {
            sum += a.to(b);
            of += 1.0;
        }
    }
    (of > 0.0).then(|| sum / of)
}

/// How much of one is the other.
fn same(beats: Beats<'_>, a: &Candidate, b: &Candidate) -> f32 {
    alike(beats, a.from..a.to, b.from).unwrap_or(0.0)
}

/// Where to cut from `from` to `to` seconds, in samples: just before what begins there begins, and as
/// long as the sound itself takes to come round.
pub fn cut(heard: &Heard, sound: &[f32], from: f64, to: f64) -> (usize, usize) {
    let rate = f64::from(RATE);
    let grid = (to - from) * rate;
    let start = attack(sound, from * rate);
    let long = grid + later(heard, from, to) * HOP as f64;
    let end = ((start as f64 + long).round() as usize).min(sound.len());
    (start, end)
}

/// The sample just before the attack nearest `at`, or `at` where there is none.
fn attack(sound: &[f32], at: f64) -> usize {
    const REACH: i64 = RATE as i64 / 25;
    const STEP: i64 = RATE as i64 / 1000;
    let loud = |from: i64| {
        let from = from.clamp(0, sound.len() as i64) as usize;
        let here = &sound[from..(from + STEP as usize * 3).min(sound.len())];
        here.iter().map(|v| v.abs()).sum::<f32>() / here.len().max(1) as f32
    };
    let middle = at.round() as i64;
    let mut best = (0.0, middle);
    let mut most = 1e-6_f32;
    for i in (middle - REACH..=middle + REACH).step_by(STEP as usize) {
        let (before, after) = (loud(i - STEP * 3), loud(i));
        most = most.max(after);
        let off = (i - middle) as f32 / (REACH as f32 * 0.5);
        let rise = (after - before) * (-0.5 * off * off).exp();
        if rise > best.0 {
            best = (rise, i);
        }
    }
    // Only where something does begin.
    let start = if best.0 > 0.15 * most {
        best.1 - STEP
    } else {
        middle
    };
    let start = start.clamp(0, sound.len() as i64) as usize;
    // On a sample that is nothing, so that the start of a file is no click.
    let crosses = |i: &usize| sound[*i].signum() != sound[i - 1].signum();
    let back = (start.saturating_sub(STEP as usize * 2).max(1)..start).rev();
    back.filter(|i| *i < sound.len())
        .find(crosses)
        .unwrap_or(start)
}

/// How much later than `to` what began at `from` begins again, in readings: the shift at which two beats
/// after the one are most like two after the other.
fn later(heard: &Heard, from: f64, to: f64) -> f64 {
    const REACH: i64 = 8;
    let (a, b) = (from * ONSETS, to * ONSETS);
    let n = (1.2 * ONSETS) as i64;
    let at = |i: f64| {
        let (whole, part) = (i.floor(), i.fract() as f32);
        let of = |i: f64| heard.all.get(i as usize).copied().unwrap_or(0.0);
        if whole < 0.0 {
            0.0
        } else {
            of(whole) * (1.0 - part) + of(whole + 1.0) * part
        }
    };
    if b as i64 + n / 2 > heard.all.len() as i64 {
        return 0.0;
    }
    let first: Vec<f32> = (-4..n).map(|i| at(a + i as f64)).collect();
    let alike = |shift: i64| {
        let other: Vec<f32> = (-4..n).map(|i| at(b + (i + shift) as f64)).collect();
        together(&first, &other)
    };
    let said: Vec<f64> = (-REACH..=REACH).map(|s| f64::from(alike(s))).collect();
    let top = (1..said.len() - 1).max_by(|x, y| said[*x].total_cmp(&said[*y]));
    let Some(top) = top.filter(|t| said[*t] > 0.6) else {
        return 0.0;
    };
    let (before, here, after) = (said[top - 1], said[top], said[top + 1]);
    if here <= before || here < after {
        return 0.0;
    }
    top as f64 - REACH as f64 + 0.5 * (before - after) / (before - 2.0 * here + after)
}

fn together(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().max(1) as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        ab += (a - ma) * (b - mb);
        aa += (a - ma).powi(2);
        bb += (b - mb).powi(2);
    }
    ab / (aa * bb).sqrt().max(1e-9)
}

// SPDX-License-Identifier: AGPL-3.0-or-later

//! How well a clock's beats sit on a person's marks.

use crate::marks::Marks;

/// How far a beat may be from its mark, in seconds.
const NEAR: f64 = 0.07;

/// The head of a track left out of its F, as the published figures leave it out.
const HEAD: f64 = 5.0;

/// Marks in a row hit, with no beat between them, for the clock to be on.
const ON: usize = 8;

/// Which count of the marks the clock's beats fit best.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Marked,
    Double,
    Half,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Self::Marked => "x1",
            Self::Double => "x2",
            Self::Half => "x1/2",
        }
    }
}

pub struct Score {
    pub beat: f64,
    /// The best of the marks as they are, with one between each two, and every other one.
    pub forgiven: f64,
    pub level: Level,
    /// `None` where no downbeat is marked.
    pub downbeat: Option<f64>,
    /// Seconds from the first mark, or from the first after a break, to the first of [`ON`] in a
    /// row. Infinite for never.
    pub lock: f64,
    pub relocks: Vec<f64>,
}

/// Scores the times of beats and of downbeats, both in order.
pub fn score(marks: &Marks, beats: &[f64], downbeats: &[f64]) -> Score {
    let every: Vec<f64> = marks.beats.iter().map(|m| m.at).collect();
    let (from, to) = (every[0].max(HEAD), every[every.len() - 1]);
    let scored = |times: &[f64]| -> Vec<f64> {
        (times.iter().copied())
            .filter(|&t| t >= from - NEAR && t <= to + NEAR && !marks.in_break(t))
            .collect()
    };
    let heard = scored(beats);
    let levels = levels(marks, &every);
    let (mut best, mut forgiven) = (0, -1.0);
    for (i, (_, times)) in levels.iter().enumerate() {
        let f = f_measure(&scored(times), &heard);
        if f > forgiven {
            (best, forgiven) = (i, f);
        }
    }
    let (level, fits) = &levels[best];

    let marked: Vec<f64> = (marks.beats.iter().filter(|m| m.downbeat))
        .map(|m| m.at)
        .collect();
    let mut parts = vec![f64::NEG_INFINITY];
    parts.extend(marks.breaks.iter().map(|b| b.1));
    let mut locks = parts.iter().filter(|p| **p < to).map(|&part| {
        let end = (marks.breaks.iter().map(|b| b.0))
            .find(|&b| b > part)
            .unwrap_or(f64::INFINITY);
        let part: Vec<f64> = (fits.iter().copied())
            .filter(|&t| t >= part && t < end)
            .collect();
        time_on(&part, beats)
    });
    Score {
        beat: f_measure(&scored(&every), &heard),
        forgiven,
        level: *level,
        downbeat: (!marked.is_empty()).then(|| f_measure(&scored(&marked), &scored(downbeats))),
        lock: locks.next().unwrap_or(f64::INFINITY),
        relocks: locks.collect(),
    }
}

/// The marks as they are, with one more between each two, and every other one from either.
fn levels(marks: &Marks, every: &[f64]) -> Vec<(Level, Vec<f64>)> {
    let mut double = Vec::with_capacity(2 * every.len());
    for pair in every.windows(2) {
        double.push(pair[0]);
        // Across a break the marks say nothing of what is between.
        if !marks.breaks.iter().any(|b| b.0 < pair[1] && b.1 > pair[0]) {
            double.push(f64::midpoint(pair[0], pair[1]));
        }
    }
    double.extend(every.last());
    let other = |from: usize| every.iter().copied().skip(from).step_by(2).collect();
    vec![
        (Level::Marked, every.to_vec()),
        (Level::Double, double),
        (Level::Half, other(0)),
        (Level::Half, other(1)),
    ]
}

/// Twice the hits over all there are of both: 1 for every mark hit and nothing else.
pub fn f_measure(marks: &[f64], beats: &[f64]) -> f64 {
    if marks.is_empty() && beats.is_empty() {
        return 1.0;
    }
    let (mut m, mut b, mut hits) = (0, 0, 0);
    while m < marks.len() && b < beats.len() {
        let off = beats[b] - marks[m];
        if off.abs() <= NEAR {
            (m, b, hits) = (m + 1, b + 1, hits + 1);
        } else if off < 0.0 {
            b += 1;
        } else {
            m += 1;
        }
    }
    f64::from(2 * hits) / (marks.len() + beats.len()) as f64
}

/// Seconds from the first mark to the first of [`ON`] in a row that are hit and have nothing
/// between them.
fn time_on(marks: &[f64], beats: &[f64]) -> f64 {
    let on = |run: &[f64]| {
        let inside = |t: &&f64| **t >= run[0] - NEAR && **t <= run[ON - 1] + NEAR;
        let beats: Vec<f64> = beats.iter().filter(inside).copied().collect();
        beats.len() == ON && beats.iter().zip(run).all(|(b, m)| (b - m).abs() <= NEAR)
    };
    (marks.windows(ON).find(|run| on(run))).map_or(f64::INFINITY, |run| run[0] - marks[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::Mark;

    fn every(period: f64, from: f64, n: u32) -> Vec<f64> {
        (0..n).map(|i| from + f64::from(i) * period).collect()
    }

    fn marks(times: &[f64]) -> Marks {
        Marks {
            beats: (times.iter().enumerate())
                .map(|(i, &at)| Mark {
                    at,
                    downbeat: i % 4 == 0,
                })
                .collect(),
            breaks: Vec::new(),
        }
    }

    #[test]
    fn double_and_half_are_forgiven_and_off_the_beat_is_not() {
        let marks = marks(&every(0.5, 0.0, 100));
        let right = score(&marks, &every(0.5, 0.05, 100), &every(2.0, 0.05, 25));
        assert_eq!((right.beat, right.forgiven), (1.0, 1.0));
        assert_eq!((right.downbeat, right.lock), (Some(1.0), 0.0));
        let double = score(&marks, &every(0.25, 0.0, 199), &[]);
        assert!(double.beat < 0.7 && double.forgiven > 0.99);
        assert_eq!(double.level, Level::Double);
        let half = score(&marks, &every(1.0, 0.5, 50), &[]);
        assert!(half.beat < 0.7 && half.forgiven > 0.99);
        assert_eq!(half.level, Level::Half);
        let off = score(&marks, &every(0.5, 0.25, 100), &[]);
        assert_eq!(off.beat, 0.0);
        assert!(off.forgiven < 0.7 && off.lock.is_infinite());
    }

    #[test]
    fn a_break_is_not_scored_and_the_way_back_is_timed() {
        let mut times = every(0.5, 0.0, 40);
        times.extend(every(0.5, 40.0, 40));
        let mut marks = marks(&times);
        marks.breaks = vec![(20.0, 40.0)];
        // Right to the break, on through it, and right again from two seconds after.
        let mut beats = every(0.5, 0.0, 40);
        beats.extend(every(0.7, 20.1, 28));
        beats.extend(every(0.5, 42.0, 36));
        let score = score(&marks, &beats, &[]);
        assert_eq!(score.relocks, [2.0]);
        assert!(score.beat > 0.95, "{}", score.beat);
    }
}

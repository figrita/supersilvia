// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the picture of a video changes to another: the cuts of what was edited before, a tape or
//! found footage.
//!
//! **A cut is a step that stands out of the ones around it, and stays.** Every frame is held against
//! the one before it ([`super::apart`]). In a fast pan each of them is as far as the next and none
//! stands out. A flash is taken back, so what was before it and what comes after are alike. In a
//! dissolve or a fade there is no one place where the picture changes, and it is no cut.
//!
//! A shot is a fifth of a second at least: anything shorter between two is part of one of them.
//!
//! Every frame of the file is decoded for it, so it is worked out only when it is asked for, and
//! kept in the project's `cache/`.

use super::apart::Small;
use super::clip;
use super::gray::Grays;
use crate::timeline::shots::Shots;
use std::collections::VecDeque;
use std::path::Path;

/// How tall the pictures are that it is worked out from.
const TALL: u32 = 90;

/// What a kept file begins with, before the video's rate and the first frame of each shot.
const KEPT: [u8; 4] = *b"shot";

/// Where the picture of the video at `source` changes: read from `cache`, or worked out and kept
/// there. `copy` is its converted copy, where there is one. Blocks for as long as decoding takes:
/// **call this on a worker.** `far` is told how far it is, 0 to 1, and `stopped` gives it up.
///
/// # Errors
/// It has no picture, it could not be decoded, or it was stopped.
pub fn at(
    cache: &Path,
    source: &Path,
    copy: Option<&Path>,
    (stopped, far): (&dyn Fn() -> bool, &dyn Fn(f32)),
) -> Result<Shots, String> {
    let kept = clip::shots_path(cache, source)
        .ok_or_else(|| format!("{}: cannot read", source.display()))?;
    if let Some(shots) = std::fs::read(&kept).ok().and_then(|bytes| read(&bytes)) {
        return Ok(shots);
    }
    let from_copy = copy.and_then(|copy| {
        of(copy, (stopped, far))
            .inspect_err(|e| log::debug!("no shots from the converted copy: {e}"))
            .ok()
    });
    let shots = from_copy.map_or_else(|| of(source, (stopped, far)), Ok)?;
    // Beside its place until it is whole, so one cut short is never read back.
    let partial = kept.with_extension(format!("shots.{}.part", std::process::id()));
    std::fs::create_dir_all(cache)
        .and_then(|()| std::fs::write(&partial, written(&shots)))
        .and_then(|()| std::fs::rename(&partial, &kept))
        .map_err(|e| format!("{}: {e}", kept.display()))?;
    Ok(shots)
}

fn of(path: &Path, (stopped, far): (&dyn Fn() -> bool, &dyn Fn(f32))) -> Result<Shots, String> {
    let mut frames = Grays::open(path, TALL)?;
    let info = frames.info();
    let (mut finder, mut numbers) = (None, Vec::new());
    while let Some(gray) = frames.next(stopped)? {
        let finder = finder.get_or_insert_with(|| Finder::new(gray.size, info.fps));
        finder.see(&gray.levels);
        numbers.push(gray.number as u32);
        far((gray.number + 1) as f32 / info.frames.max(1) as f32);
    }
    let finder = finder.ok_or_else(|| format!("{}: no pictures in it", path.display()))?;
    Ok(Shots {
        fps: info.fps,
        starts: finder.cuts().into_iter().map(|at| numbers[at]).collect(),
    })
}

fn written(shots: &Shots) -> Vec<u8> {
    let starts = shots.starts.iter().flat_map(|start| start.to_le_bytes());
    let rate = shots.fps.to_le_bytes();
    KEPT.into_iter().chain(rate).chain(starts).collect()
}

/// What was kept, or `None` for a file that is not one of these.
fn read(bytes: &[u8]) -> Option<Shots> {
    let (fps, starts) = bytes.strip_prefix(&KEPT)?.split_first_chunk::<8>()?;
    let (starts, rest) = starts.as_chunks::<4>();
    let fps = f64::from_le_bytes(*fps);
    (rest.is_empty() && fps.is_finite() && fps > 0.0).then(|| Shots {
        fps,
        starts: starts.iter().map(|s| u32::from_le_bytes(*s)).collect(),
    })
}

/// How far a picture is at least from the one before it to be another.
const STEP: f32 = 0.2;

/// How near it has to come back to for the step not to stay.
const BACK: f32 = 0.13;

/// How many times as far as is usual around it.
const OUT: f32 = 1.8;

/// Seconds that what comes after has to stay for, and to either side of a step that it is held
/// against.
const STAYS: f64 = 0.2;
const AROUND: f64 = 0.4;

/// Finds the cuts of a video from its pictures, one after the other.
struct Finder {
    size: (usize, usize),
    stays: usize,
    around: usize,
    /// How far each picture is from the one before it.
    steps: Vec<f32>,
    last: VecDeque<Small>,
    cuts: Vec<usize>,
}

impl Finder {
    /// For pictures of this size, so many a second.
    fn new(size: (usize, usize), fps: f64) -> Self {
        let frames = |seconds: f64| ((seconds * fps).round() as usize).max(3);
        Self {
            size,
            stays: frames(STAYS),
            around: frames(AROUND),
            steps: Vec::new(),
            last: VecDeque::new(),
            cuts: Vec::new(),
        }
    }

    /// The next picture: its gray levels, row by row.
    fn see(&mut self, gray: &[u8]) {
        let small = Small::of(gray, self.size);
        let step = self.last.back().map_or(0.0, |was| small.far_from(was));
        self.steps.push(step);
        self.last.push_back(small);
        if self.last.len() > self.stays + self.around + 1 {
            self.last.pop_front();
        }
        if let Some(at) = self.steps.len().checked_sub(self.around + 1) {
            self.look(at);
        }
    }

    /// The pictures that are the first of another shot.
    fn cuts(mut self) -> Vec<usize> {
        for at in self.steps.len().saturating_sub(self.around)..self.steps.len() {
            self.look(at);
        }
        self.cuts
    }

    /// Whether picture `at` is the first of another shot, once those after it are there.
    fn look(&mut self, at: usize) {
        if self.stands_out(at) && self.stays(at) {
            match self.cuts.last_mut() {
                // What is between two that are this near is no shot.
                Some(last) if at - *last < self.stays => {
                    if self.steps[at] > self.steps[*last] {
                        *last = at;
                    }
                }
                _ => self.cuts.push(at),
            }
        }
    }

    /// Whether the step to picture `at` is the largest of the ones beside it, and much larger than
    /// is usual around it.
    fn stands_out(&self, at: usize) -> bool {
        let step = self.steps[at];
        let largest = |steps: &[f32]| steps.iter().copied().fold(0.0, f32::max);
        let (before, after) = self.steps.split_at(at);
        let before = &before[at.saturating_sub(2)..];
        let after = &after[1..after.len().min(3)];
        if step < STEP / 2.0 || largest(before) > step || largest(after) >= step {
            return false;
        }
        let from = at.saturating_sub(self.around).max(1);
        let to = (at + self.around + 1).min(self.steps.len());
        let around = (from..to).filter(|i| i.abs_diff(at) > 1);
        let mut around: Vec<f32> = around.map(|i| self.steps[i]).collect();
        around.sort_by(|a, b| b.total_cmp(a));
        // But for the few that are largest: another cut, or a flash.
        let usual = around.get(around.len() / 7).copied().unwrap_or(0.0);
        step >= OUT * usual
    }

    /// Whether nothing after picture `at` is like anything before it.
    fn stays(&self, at: usize) -> bool {
        let first = self.steps.len() - self.last.len();
        let at = at - first;
        let (before, after) = (
            at.min(self.stays),
            (self.last.len() - at).min(self.stays + 1),
        );
        let far = |was: usize, is: usize| self.last[is].far_from(&self.last[was]);
        // Where one picture is half of either, the ones beside it are as far apart as any.
        let step = far(at - 1, at);
        if step < STEP && (after < 2 || far(at - 1, at + 1) < STEP) {
            return false;
        }
        let least = BACK.max(step / 3.0).min(STEP);
        let then = (1..after).map(|by| (at - 1, at + by));
        let had = (1..before).map(|by| (at - 1 - by, at));
        let both = (1..before.min(after)).map(|by| (at - 1 - by, at + by));
        then.chain(had)
            .chain(both)
            .all(|(was, is)| far(was, is) >= least)
    }
}

#[cfg(test)]
mod tests {
    use super::super::apart::tests::{SIZE, picture, seen, wall};
    use super::*;

    /// Twenty-five a second: five of them are the least that a shot is.
    fn cuts(pictures: impl IntoIterator<Item = Vec<u8>>) -> Vec<usize> {
        let mut finder = Finder::new(SIZE, 25.0);
        for picture in pictures {
            finder.see(&picture);
        }
        finder.cuts()
    }

    /// So many pictures of a wall, by a camera that goes so many pixels a picture across it.
    fn shot(number: u32, pictures: usize, each: f32) -> impl Iterator<Item = Vec<u8>> {
        let wall = wall(number);
        (0..pictures).map(move |i| seen(&wall, (i as f32 * each, 0.0)))
    }

    /// This much of the later one over the other.
    fn mixed(was: &[u8], is: &[u8], part: f32) -> Vec<u8> {
        let both = was.iter().zip(is);
        both.map(|(a, b)| (f32::from(*a) * (1.0 - part) + f32::from(*b) * part).round() as u8)
            .collect()
    }

    /// A slow pan, a still, one at a tenth of the picture every frame, and another still.
    #[test]
    fn a_cut_is_found_whatever_the_camera_does() {
        let film = shot(1, 40, 1.0)
            .chain(shot(2, 40, 0.0))
            .chain(shot(3, 30, 16.0))
            .chain(shot(4, 40, 0.0));
        assert_eq!(cuts(film), [40, 80, 110]);
        assert!(cuts(shot(3, 60, 16.0)).is_empty());
        assert!(cuts(shot(3, 1, 0.0)).is_empty());
        // Right at either end there is as good a one: after its first picture, and before its last.
        assert_eq!(cuts(shot(1, 1, 0.0).chain(shot(2, 30, 0.0))), [1]);
        assert_eq!(cuts(shot(1, 30, 0.0).chain(shot(2, 1, 0.0))), [30]);
    }

    /// Two white pictures, and three of something else, between those of one shot.
    #[test]
    fn what_is_taken_back_is_no_cut() {
        for between in [vec![picture(|_, _| 255.0); 2], shot(9, 3, 0.0).collect()] {
            let film = shot(1, 40, 1.0).enumerate();
            let film = film.flat_map(|(i, own)| {
                let more = if i == 20 { between.clone() } else { Vec::new() };
                more.into_iter().chain([own])
            });
            assert!(cuts(film).is_empty());
        }
        // Between two shots it is a part of either.
        let film = shot(1, 30, 0.0)
            .chain(shot(2, 3, 0.0))
            .chain(shot(3, 30, 0.0));
        let found = cuts(film);
        assert!(matches!(found[..], [30 | 33]), "{found:?}");
    }

    /// Over half a second there is no place where it changes. With one picture that is half of
    /// either, there is one.
    #[test]
    fn a_dissolve_is_no_cut_and_a_blended_picture_is_one() {
        let [was, is] = [1, 2].map(|n| seen(&wall(n), (0.0, 0.0)));
        let through = |many: usize| {
            let parts = (1..=many).map(move |i| i as f32 / (many + 1) as f32);
            let between = parts.map(|part| mixed(&was, &is, part)).collect::<Vec<_>>();
            shot(1, 30, 0.0).chain(between).chain(shot(2, 30, 0.0))
        };
        assert!(cuts(through(14)).is_empty());
        let found = cuts(through(1));
        assert!(matches!(found[..], [30 | 31]), "{found:?}");
    }

    #[test]
    fn what_is_kept_is_read_back() {
        let shots = Shots {
            fps: 30_000.0 / 1001.0,
            starts: vec![7, 215_784],
        };
        let kept = written(&shots);
        assert_eq!(kept.len(), 4 + 8 + 2 * 4);
        assert_eq!(read(&kept), Some(shots));
        assert_eq!(read(&kept[..kept.len() - 1]), None);
        assert_eq!(read(&kept[1..]), None);
        assert_eq!(read(&[]), None);
        let one = Shots {
            fps: 25.0,
            starts: Vec::new(),
        };
        assert_eq!(read(&written(&one)), Some(one));
    }
}

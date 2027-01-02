// SPDX-License-Identifier: AGPL-3.0-or-later

//! The shots a video was edited together from, and the frames of a timeline they begin on.

use super::{Clip, Fps, Frames};

/// Where the picture of a video changes to another. The first shot of all is not named: it is there
/// from the start.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shots {
    /// The video's own frames per second.
    pub fps: f64,
    /// The first frame of each shot after the first, counted from the video's own first.
    pub starts: Vec<u32>,
}

impl Shots {
    /// The frames of a timeline at `fps` that are the first of `clip` to show another shot than the
    /// one before them. None in one that is held, which shows one frame of its source.
    pub fn within(&self, clip: &Clip, fps: Fps) -> Vec<Frames> {
        // Which frame of the file is seen: the one that is on at that second.
        let seen = |at| (clip.second_at(at, fps) * self.fps + 1e-6).floor();
        let forward = clip.speed > 0.0;
        let begins = |start: &u32| {
            let start = f64::from(*start);
            let past = |at| (seen(at) >= start) == forward;
            let near = clip.start + clip.into_at(start / self.fps, fps)?.round() as Frames;
            (near - 2..=near + 2).find(|at| past(*at))
        };
        let inside = |at: &Frames| clip.start < *at && *at < clip.end();
        let mut at: Vec<Frames> = self
            .starts
            .iter()
            .filter_map(begins)
            .filter(inside)
            .collect();
        at.sort_unstable();
        at.dedup();
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{ClipId, Source};

    fn clip(from: f64, speed: f64) -> Clip {
        let mut clip = Clip::new(ClipId(9), Source::Video("a".into()), 100, 60);
        (clip.from, clip.speed) = (from, speed);
        clip
    }

    /// A film of 24 frames a second whose shots begin on frames 12, 30 and 31, on a timeline of 30:
    /// they are at 0.5 s, 1.25 s and 1.2917 s.
    #[test]
    fn a_shot_begins_on_the_first_frame_that_shows_it() {
        let shots = Shots {
            fps: 24.0,
            starts: vec![12, 30, 31],
        };
        let of = |clip: &Clip| shots.within(clip, Fps::whole(30));
        // Frame 15 is at 0.5 s, 38 the first after 1.25 s, which is 37.5, and 39 after 38.75.
        assert_eq!(of(&clip(0.0, 1.0)), [115, 138, 139]);
        // From 0.5 s on it begins with the second shot, which is no cut in it.
        assert_eq!(of(&clip(0.5, 1.0)), [123, 124]);
        // Three times as fast each is a third as far in: 5, and the other two both in 13.
        assert_eq!(of(&clip(0.0, 3.0)), [105, 113]);
        // Backwards from 1.5 s: the first frame before 1.2917 s is 7, at 1.2667 s; the first before
        // 1.25 s is 8, at 1.2333; and the first before 0.5 s is 31, at 0.4667.
        assert_eq!(of(&clip(1.5, -1.0)), [107, 108, 131]);
        assert!(of(&clip(0.5, 0.0)).is_empty());
    }

    /// Two hours in, at the rate of a camera, every frame of the timeline is that of the file.
    #[test]
    fn a_long_video_is_cut_on_its_own_frames() {
        let fps = Fps::ntsc(30);
        let starts: Vec<u32> = (0..60).map(|i| 215_784 + i).collect();
        let shots = Shots {
            fps: 30_000.0 / 1001.0,
            starts,
        };
        let clip = clip(fps.seconds(215_784), 1.0);
        let every: Vec<Frames> = (101..160).collect();
        assert_eq!(shots.within(&clip, fps), every);
    }
}

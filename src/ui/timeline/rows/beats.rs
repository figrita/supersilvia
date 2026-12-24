// SPDX-License-Identifier: AGPL-3.0-or-later

//! The beats of a timeline's music: where they lie on the rows, and what catches on them.

use super::lay::Lay;
use crate::timeline::wave::Wave;
use crate::timeline::{Clip, ClipId, Fps, Frames, Source, Timeline, edit};
use crate::ui::timeline::Media;
use std::collections::BTreeSet;

/// The least points from one beat to the next for them to be of use to a hand: nearer than this
/// there is one wherever it lets go.
const APART: f64 = 12.0;

/// Frames of the timeline to a second of what `clip` plays, below nought where it plays
/// backwards.
fn rate(clip: &Clip, fps: Fps) -> f64 {
    1.0 / (fps.seconds(1) * clip.speed)
}

/// The frames a clip's beats are on, in the order they are in its file.
fn on(clip: &Clip, wave: &Wave, fps: Fps) -> Vec<Frames> {
    let rate = rate(clip, fps);
    if !rate.is_finite() {
        return Vec::new();
    }
    let place = |beat: &f32| clip.start + ((f64::from(*beat) - clip.from) * rate).round() as Frames;
    let beats = wave.beats.iter().map(place);
    beats.filter(|at| clip.holds(*at)).collect()
}

/// The same, and none where they are too close together on screen to be told from each other.
pub(super) fn apart(lay: &Lay, clip: &Clip, wave: &Wave, fps: Fps) -> Vec<Frames> {
    let [first, .., last] = wave.beats[..] else {
        return Vec::new();
    };
    let each = f64::from(last - first) / (wave.beats.len() - 1) as f64 * rate(clip, fps).abs();
    if each * f64::from(lay.scale) < APART {
        return Vec::new();
    }
    on(clip, wave, fps)
}

/// Every beat of the music on `timeline`, in order. Sound that is a video's own is not music.
pub(super) fn all(timeline: &Timeline, media: &dyn Media) -> Vec<Frames> {
    let beats = |clip: &Clip, wave: &Wave| on(clip, wave, timeline.fps);
    gathered(timeline, &BTreeSet::new(), media, beats)
}

/// The beats a hand can catch on: those far enough apart on screen, and not of what it holds.
pub(super) fn catching(
    lay: &Lay,
    timeline: &Timeline,
    held: &BTreeSet<ClipId>,
    media: &dyn Media,
) -> Vec<Frames> {
    let beats = |clip: &Clip, wave: &Wave| apart(lay, clip, wave, timeline.fps);
    gathered(timeline, held, media, beats)
}

fn gathered(
    timeline: &Timeline,
    except: &BTreeSet<ClipId>,
    media: &dyn Media,
    beats: impl Fn(&Clip, &Wave) -> Vec<Frames>,
) -> Vec<Frames> {
    let mut all = Vec::new();
    for clip in timeline.clips() {
        let music = matches!(clip.source, Source::Sound(_)) && clip.link.is_none();
        if music
            && !except.contains(&clip.id)
            && let Some(wave) = media.wave(&clip.source)
        {
            all.extend(beats(clip, &wave));
        }
    }
    all.sort_unstable();
    all.dedup();
    all
}

/// [`edit::caught`], on `edges` of clips and what else is there, and on a beat where none of
/// those is in reach.
pub(super) fn caught(
    held: &[Frames],
    by: Frames,
    edges: &[Frames],
    beats: &[Frames],
    reach: Frames,
) -> (Frames, Option<Frames>) {
    let there = edit::caught(held, by, edges, reach);
    if there.1.is_some() {
        return there;
    }
    edit::caught(held, by, beats, reach)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Rect, pos2};

    /// Music at a beat every half second, from its first second and at twice its speed: each beat
    /// is a quarter second of the timeline.
    #[test]
    fn beats_lie_where_they_are_heard() {
        let wave = Wave {
            beats: (0..40).map(|i| i as f32 * 0.5).collect(),
            ..Wave::default()
        };
        let mut clip = Clip::new(ClipId(1), Source::Sound("a.ogg".into()), 100, 60);
        (clip.from, clip.speed) = (1.0, 2.0);
        let lanes = Rect::from_min_max(pos2(0.0, 0.0), pos2(900.0, 100.0));
        let mut lay = Lay::new(lanes);
        lay.scale = 4.0;
        let fps = Fps::whole(25);
        // Six frames and a quarter apart: 100, 106.25, 112.5, 118.75.
        assert_eq!(apart(&lay, &clip, &wave, fps)[..4], [100, 106, 113, 119]);
        assert_eq!(apart(&lay, &clip, &wave, fps).len(), 10);
        lay.scale = 1.5;
        assert!(apart(&lay, &clip, &wave, fps).is_empty(), "nine points");
        assert_eq!(on(&clip, &wave, fps).len(), 10, "and they are there");
        // An edge of a clip is caught on before a nearer beat.
        assert_eq!(caught(&[103], 0, &[106], &[104], 4), (3, Some(106)));
        assert_eq!(caught(&[103], 0, &[110], &[104], 4), (1, Some(104)));
    }
}

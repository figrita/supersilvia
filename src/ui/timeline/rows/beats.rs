// SPDX-License-Identifier: AGPL-3.0-or-later

//! The beats of a timeline's music: where they lie on the rows, and what catches on them.

use super::lay::Lay;
use crate::timeline::wave::Wave;
use crate::timeline::{Clip, ClipId, Fps, Frames, Source, Timeline, edit};
use crate::ui::timeline::Media;
use std::collections::BTreeSet;

/// The least points from one beat to the next for them to be of use: nearer than this there is
/// one wherever a hand lets go.
const APART: f64 = 12.0;

/// The frames a clip's beats are on, where they are far enough apart on screen to be told from
/// each other.
pub(super) fn on(lay: &Lay, clip: &Clip, wave: &Wave, fps: Fps) -> Vec<Frames> {
    let [first, .., last] = wave.beats[..] else {
        return Vec::new();
    };
    // Frames of the timeline to a second of the sound.
    let to = 1.0 / (fps.seconds(1) * clip.speed);
    let each = f64::from(last - first) / (wave.beats.len() - 1) as f64 * to.abs();
    if !each.is_finite() || each * f64::from(lay.scale) < APART {
        return Vec::new();
    }
    let place = |beat: &f32| clip.start + ((f64::from(*beat) - clip.from) * to).round() as Frames;
    let beats = wave.beats.iter().map(place);
    beats.filter(|at| clip.holds(*at)).collect()
}

/// Every beat of the music on `timeline` that is not on one of `except`. Sound that is a video's
/// own is not music.
pub(super) fn all(
    lay: &Lay,
    timeline: &Timeline,
    except: &BTreeSet<ClipId>,
    media: &dyn Media,
) -> Vec<Frames> {
    let mut all = Vec::new();
    for clip in timeline.clips() {
        let music = matches!(clip.source, Source::Sound(_)) && clip.link.is_none();
        if music
            && !except.contains(&clip.id)
            && let Some(wave) = media.wave(&clip.source)
        {
            all.extend(on(lay, clip, &wave, timeline.fps));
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
        assert_eq!(on(&lay, &clip, &wave, fps)[..4], [100, 106, 113, 119]);
        assert_eq!(on(&lay, &clip, &wave, fps).len(), 10);
        lay.scale = 1.5;
        assert!(on(&lay, &clip, &wave, fps).is_empty(), "nine points apart");
        // An edge of a clip is caught on before a nearer beat.
        assert_eq!(caught(&[103], 0, &[106], &[104], 4), (3, Some(106)));
        assert_eq!(caught(&[103], 0, &[110], &[104], 4), (1, Some(104)));
    }
}

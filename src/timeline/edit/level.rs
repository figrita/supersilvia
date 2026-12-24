// SPDX-License-Identifier: AGPL-3.0-or-later

//! The volumes of sounds, set from how loud each is: music that dips while a voice is heard over
//! it, and a sound brought up to full.
//!
//! Both leave what a hand would: keys and a number, on the line across the clip.

use super::{Change, setting};
use crate::timeline::curve::{Curve, Ease, Key};
use crate::timeline::wave::Wave;
use crate::timeline::{Clip, ClipId, Fps, Frames, Knob, Row, RowKind, Source, Timeline};
use std::collections::BTreeSet;
use std::sync::Arc;

/// What a sound dips to, of its own volume: twelve decibels down.
const DIP: f32 = 0.25;

/// The least that is heard as somebody speaking, of full. Under it is the room they are in.
const HEARD: f32 = 0.04;

/// Seconds it takes to go down, which is over as the voice begins, and to come back after it.
const DOWN: f64 = 0.3;
const UP: f64 = 0.8;

/// The longest silence, in seconds, that is somebody taking a breath: it stays down through one.
const BREATH: f64 = 1.5;

/// The loudest a sound is brought up to, a decibel under full.
const FULL: f32 = 0.89;

/// The sounds among `ids`, each down while any other sound on the timeline is heard over it and
/// at its own volume between. What it is at its loudest is taken for its own, so one that dips
/// already dips afresh. A sound nothing is heard over stays as it is.
pub fn dipping(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    wave: impl Fn(&Source) -> Option<Arc<Wave>>,
) -> Vec<Change> {
    let fps = timeline.fps;
    let over = others(timeline, ids).filter_map(|clip| Some((clip, wave(&clip.source)?)));
    let over: Vec<(&Clip, Arc<Wave>)> = over.collect();
    let [down, up, breath] = [DOWN, UP, BREATH].map(|s| fps.nearest(s).max(1));
    setting(timeline, ids, |clip| {
        if clip.source.kind() != RowKind::Sound {
            return;
        }
        let full = loudest(clip);
        let key = |at: Frames, value| Key {
            at: at - clip.start,
            value,
            ease: Ease::Smooth,
        };
        let spans = heard(&over, (clip.start, clip.end()), breath, fps);
        let keys = spans.into_iter().flat_map(|(from, to)| {
            let low = full * DIP;
            [
                key(from - down, full),
                key(from, low),
                key(to, low),
                key(to + up, full),
            ]
        });
        if let Ok(curve) = Curve::try_from(keys.collect::<Vec<_>>()) {
            clip.knobs.remove(&Knob::Volume);
            clip.curves.insert(Knob::Volume, curve);
        }
    })
}

/// The sounds that are on, on rows that are, but for `ids`.
fn others<'a>(timeline: &'a Timeline, ids: &'a BTreeSet<ClipId>) -> impl Iterator<Item = &'a Clip> {
    let rows = timeline.rows.iter();
    let sounds = rows.filter(|row| row.kind == RowKind::Sound);
    let clips = sounds.flat_map(Row::clips_on);
    clips.filter(|clip| !ids.contains(&clip.id))
}

/// Whether there is a sound among `ids` with another one over it, heard or not.
pub fn dips(timeline: &Timeline, ids: &BTreeSet<ClipId>) -> bool {
    let sounds = timeline.clips().filter(|c| {
        let sound = c.source.kind() == RowKind::Sound;
        sound && ids.contains(&c.id)
    });
    let meet = |a: &Clip, b: &Clip| a.start < b.end() && b.start < a.end();
    let mut sounds = sounds;
    sounds.any(|clip| others(timeline, ids).any(|other| meet(clip, other)))
}

/// The stretches of `within` that any of `clips` is heard in, those with no more than `breath`
/// between them as one.
fn heard(
    clips: &[(&Clip, Arc<Wave>)],
    within: (Frames, Frames),
    breath: Frames,
    fps: Fps,
) -> Vec<(Frames, Frames)> {
    let mut on: Vec<Frames> = Vec::new();
    for (clip, wave) in clips {
        let frames = clip.start.max(within.0)..clip.end().min(within.1);
        on.extend(frames.filter(|at| {
            let gain = clip.knob(Knob::Volume, *at) * clip.faded((at - clip.start) as f64) as f32;
            peak(clip, wave, (*at, at + 1), fps) * gain > HEARD
        }));
    }
    on.sort_unstable();
    let runs = on.chunk_by(|a, b| b - a <= breath);
    runs.map(|run| (run[0], run[run.len() - 1] + 1)).collect()
}

/// The furthest from silence that `clip` gets between two frames of the timeline, as it was
/// recorded.
fn peak(clip: &Clip, wave: &Wave, (from, to): (Frames, Frames), fps: Fps) -> f32 {
    let (a, b) = (clip.second_at(from, fps), clip.second_at(to, fps));
    let (low, high) = wave.between(a.min(b), a.max(b));
    high.max(-low)
}

/// The loudest its Volume is.
fn loudest(clip: &Clip) -> f32 {
    match clip.curves.get(&Knob::Volume) {
        Some(curve) => curve.keys().iter().map(|k| k.value).fold(0.0, f32::max),
        None => clip.knob_at(Knob::Volume, 0.0),
    }
}

/// The sounds among `ids`, each as loud as it goes with nothing cut off, up to four times what it
/// was recorded at. One whose Volume moves keeps the shape of it.
pub fn leveling(
    timeline: &Timeline,
    ids: &BTreeSet<ClipId>,
    wave: impl Fn(&Source) -> Option<Arc<Wave>>,
) -> Vec<Change> {
    setting(timeline, ids, |clip| {
        if clip.source.kind() != RowKind::Sound {
            return;
        }
        let Some(wave) = wave(&clip.source) else {
            return;
        };
        let peak = peak(clip, &wave, (clip.start, clip.end()), timeline.fps);
        let now = loudest(clip);
        // What is as good as silent has nothing in it to bring up.
        if peak < 0.01 || now <= 0.0 {
            return;
        }
        let full = FULL / peak;
        match clip.curves.get_mut(&Knob::Volume) {
            Some(curve) => curve.fit(|value| Knob::Volume.fitted(value * full / now)),
            // To the hundredth its number shows.
            None => clip.set(Knob::Volume, (full * 100.0).floor() / 100.0),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::set;
    use super::*;
    use crate::timeline::{Row, RowId};

    /// Ten seconds of music on one row, and a voice of four seconds from the third, on another.
    fn talked_over() -> Timeline {
        let sound = |id, file: &str, start, length| {
            Clip::new(ClipId(id), Source::Sound(file.into()), start, length)
        };
        let mut rows = [
            Row::new(RowId(1), RowKind::Sound),
            Row::new(RowId(2), RowKind::Sound),
        ];
        rows[0].clips.push(sound(3, "music.ogg", 30, 300));
        rows[1].clips.push(sound(4, "voice.wav", 120, 120));
        Timeline {
            rows: rows.into(),
            ..Timeline::default()
        }
    }

    /// A tenth of a second each: silence for half a second, a word, a breath, another word, and
    /// silence for the rest.
    fn waves(source: &Source) -> Option<Arc<Wave>> {
        let peaks = match source.asset()? {
            "voice.wav" => (0..40)
                .map(|i| match i {
                    5..=9 | 20..=24 => (-60, 40),
                    _ => (-2, 2),
                })
                .collect(),
            _ => vec![(-30, 32); 100],
        };
        Some(Arc::new(Wave {
            rate: 10.0,
            peaks,
            beats: Vec::new(),
        }))
    }

    fn volumes(timeline: &Timeline, at: &[Frames]) -> Vec<f32> {
        let music = timeline.clip(ClipId(3)).unwrap();
        at.iter().map(|at| music.knob(Knob::Volume, *at)).collect()
    }

    #[test]
    fn music_is_down_while_a_voice_is_heard_and_up_again_after() {
        let timeline = talked_over();
        assert!(dips(&timeline, &set(&[3])) && !dips(&timeline, &set(&[3, 4])));
        let dipped = timeline
            .apply(&dipping(&timeline, &set(&[3]), waves))
            .unwrap();
        // The words are from 135 to 150 and from 180 to 195: one stretch, with a breath in it.
        let keys = dipped.clip(ClipId(3)).unwrap().curves[&Knob::Volume].keys();
        let keys: Vec<_> = keys.iter().map(|k| (k.at + 30, k.value)).collect();
        assert_eq!(keys, [(126, 1.0), (135, 0.25), (195, 0.25), (219, 1.0)]);
        assert_eq!(volumes(&dipped, &[30, 160, 329]), [1.0, 0.25, 1.0]);
        // Again is the same, and with the voice elsewhere it is down there and not here.
        assert!(dipping(&dipped, &set(&[3]), waves).is_empty());
        let mut later = dipped.clone();
        later.rows[1].clips[0].start = 200;
        let again = later.apply(&dipping(&later, &set(&[3]), waves)).unwrap();
        assert_eq!(volumes(&again, &[160, 240]), [1.0, 0.25]);
        // Nothing is heard over it with that row off, and what it had stays.
        later.rows[1].off = true;
        assert!(dipping(&later, &set(&[3]), waves).is_empty());
    }

    #[test]
    fn a_sound_is_brought_up_to_full_and_keeps_its_shape() {
        let timeline = talked_over();
        let up = |timeline: &Timeline| {
            timeline
                .apply(&leveling(timeline, &set(&[3, 4]), waves))
                .unwrap()
        };
        let louder = up(&timeline);
        let volume = |timeline: &Timeline, id| {
            let clip = timeline.clip(ClipId(id)).unwrap();
            clip.knob(Knob::Volume, clip.start)
        };
        // 0.89 of full over 32 and 60 of 127.
        assert_eq!(volume(&louder, 3), 3.53);
        assert_eq!(volume(&louder, 4), 1.88);
        assert!(leveling(&louder, &set(&[3, 4]), waves).is_empty());
        // One that dips goes up as a whole.
        let dipped = timeline
            .apply(&dipping(&timeline, &set(&[3]), waves))
            .unwrap();
        let at = volumes(&up(&dipped), &[30, 160]);
        assert!((at[0] / at[1] - 4.0).abs() < 1e-3 && at[0] > 3.5, "{at:?}");
    }
}

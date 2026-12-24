// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sounds of a timeline that keep their pitch at another speed, and the grains each is laid
//! from ([`super::stretch`]).
//!
//! **A take is what is laid as one piece**: a clip, or a run of clips that were cut out of one and
//! still meet. So a cut in it is not heard, and cutting a clip lays nothing again.
//!
//! Laying a take reads all of it, so it is done on a thread, one take at a time. What is wanted by
//! the time that one is done is what is laid next: a speed that is dragged is laid where the hand
//! has got to and not everywhere it has been.

use super::stretch::Grains;
use super::track::{RATE, Track};
use crate::timeline::curve::{Curve, Ease};
use crate::timeline::{Clip, ClipId, Fps, Frames, RowKind, Timeline};
use std::collections::HashMap;
use std::sync::{Arc, mpsc};

/// How far from where the clip before it ends one may start in its source and still be of its
/// take, in seconds: arithmetic, and not a cut anybody made.
const SAME: f64 = 1e-3;

/// A piece of sound at another speed.
#[derive(Debug, Clone, PartialEq)]
struct Take {
    file: String,
    /// The sample of the file it begins on.
    from: f64,
    speed: f64,
    /// The keys of its speed, where that moves, and how many samples a frame of theirs is.
    ramp: Option<(Curve, f64)>,
    /// How many samples it lasts.
    len: usize,
}

/// What two takes that are laid alike have the same.
type Name<'a> = (&'a str, [u64; 3], usize, Vec<(Frames, u32, Ease)>);

impl Take {
    fn name(&self) -> Name<'_> {
        let frame = self.ramp.as_ref().map_or(0.0, |(_, frame)| *frame);
        let numbers = [self.from, self.speed, frame].map(f64::to_bits);
        let keys = self.ramp.iter().flat_map(|(ramp, _)| ramp.keys());
        let keys = keys.map(|key| (key.at, key.value.to_bits(), key.ease));
        (&self.file, numbers, self.len, keys.collect())
    }

    fn lay(&self, track: &Track) -> Grains {
        let read = |at, len| track.stretch(at, len, None);
        let gone = self.ramp.as_ref().map(|(ramp, frame)| {
            let from = first(self.speed, *frame);
            move |at: f64| (ramp.sum(from + at / frame) - ramp.sum(from)) * frame
        });
        let gone = gone.as_ref().map(|gone| gone as &dyn Fn(f64) -> f64);
        Grains::plan(&read, self.from, self.speed, gone, self.len)
    }
}

/// Which frame of a clip, parts of one counted, its first sample is of. Backwards, a frame begins
/// at the end of what it shows, and so does a sample.
fn first(speed: f64, frame: f64) -> f64 {
    if speed < 0.0 { 1.0 / frame - 1.0 } else { 0.0 }
}

/// What has come of laying a take: nothing yet, its grains, or none where that failed.
type Laid = Option<Option<Arc<Grains>>>;

/// The takes a timeline plays.
#[derive(Default)]
pub struct Takes {
    wanted: Vec<(Take, Laid)>,
    /// The take each clip is of, and the sample of the timeline that begins on.
    of: HashMap<ClipId, (usize, i64)>,
    laying: Option<(Take, mpsc::Receiver<Grains>)>,
}

impl Takes {
    /// Want what `timeline` plays, and let go of the rest.
    pub fn want(&mut self, timeline: &Timeline) {
        let (wanted, of) = takes(timeline);
        let had = self.wanted.iter();
        let had: HashMap<_, _> = had.map(|(take, laid)| (take.name(), laid)).collect();
        let laid = |take: &Take| had.get(&take.name()).copied().cloned().flatten();
        let wanted = wanted.into_iter().map(|take| {
            let laid = laid(&take);
            (take, laid)
        });
        (self.wanted, self.of) = (wanted.collect(), of);
    }

    /// Take in what has been laid, and start on what is wanted next of the files that are here.
    /// True where what is heard may have changed.
    pub fn follow<'a>(&mut self, track: impl Fn(&str) -> Option<&'a Arc<Track>>) -> bool {
        let mut changed = false;
        if let Some((take, landing)) = &self.laying {
            let grains = match landing.try_recv() {
                Ok(grains) => Some(Arc::new(grains)),
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            for (_, laid) in self.wanted.iter_mut().filter(|(of, _)| of == take) {
                *laid = Some(grains.clone());
                changed = true;
            }
            self.laying = None;
        }
        let next = self.wanted.iter().filter(|(_, laid)| laid.is_none());
        let mut next =
            next.filter_map(|(take, _)| Some((take.clone(), Arc::clone(track(&take.file)?))));
        if let Some((take, track)) = next.next() {
            let (tx, landing) = mpsc::channel();
            let of = take.clone();
            std::thread::spawn(move || {
                // Whoever asked may be gone by now, and a send to nobody is not an error.
                let _ = tx.send(of.lay(&track));
            });
            self.laying = Some((take, landing));
        }
        changed
    }

    /// What `clip` is laid from, and the sample of the timeline that begins on.
    pub fn of(&self, clip: ClipId) -> Option<(&Grains, i64)> {
        let (take, start) = self.of.get(&clip)?;
        let (_, laid) = self.wanted.get(*take)?;
        Some((laid.as_ref()?.as_deref()?, *start))
    }

    /// Whether one is still to be laid, of the files `track` has: until it is it sounds as tape.
    pub fn laying(&self, track: impl Fn(&str) -> bool) -> bool {
        let to_lay = |(take, laid): &(Take, Laid)| laid.is_none() && track(&take.file);
        self.wanted.iter().any(to_lay)
    }
}

/// Every take of `timeline` that is heard, and which each clip is of.
fn takes(timeline: &Timeline) -> (Vec<Take>, HashMap<ClipId, (usize, i64)>) {
    let fps = timeline.fps;
    let samples = |frames| fps.seconds(frames) * f64::from(RATE);
    let (mut takes, mut of) = (Vec::new(), HashMap::new());
    let sounds = (timeline.rows.iter()).filter(|r| r.kind == RowKind::Sound && !r.off);
    for clips in sounds.map(|row| &row.clips) {
        let mut rest = clips.as_slice();
        while let [head, ..] = rest {
            let goes_on = |pair: &[Clip]| goes_on(&pair[0], &pair[1], fps);
            let run = 1 + rest.windows(2).take_while(|pair| goes_on(pair)).count();
            let (take, next) = rest.split_at(run);
            rest = next;
            let laid = |_: &&str| !head.off && keeps_pitch(head);
            let Some(file) = head.source.asset().filter(laid) else {
                continue;
            };
            let length: i64 = take.iter().map(|clip| clip.length).sum();
            let ramp = head.ramp().map(|ramp| (ramp.clone(), samples(1)));
            let mut from = head.from * f64::from(RATE);
            if ramp.is_some() {
                from = head.second_in(first(head.speed, samples(1)), fps) * f64::from(RATE);
            } else if head.speed < 0.0 {
                // The same, of a speed that is one all through.
                from += samples(1) * head.speed.abs() + head.speed;
            }
            let start = (samples(head.start) - 1e-4).ceil() as i64;
            of.extend(take.iter().map(|clip| (clip.id, (takes.len(), start))));
            takes.push(Take {
                file: file.to_owned(),
                from,
                speed: head.speed,
                ramp,
                // One over, for where the start is not on a whole sample.
                len: samples(length).ceil() as usize + 1,
            });
        }
    }
    (takes, of)
}

/// Whether `clip`'s sound is not as its samples are at its speed: they are at 1 and at -1, a held
/// one has none, and a tape's go up and down.
fn keeps_pitch(clip: &Clip) -> bool {
    let moves = clip.ramp().is_some();
    !clip.tape && clip.speed != 0.0 && (moves || (clip.speed.abs() - 1.0).abs() > 1e-9)
}

/// Whether `after` is more of the take `clip` is of.
pub(super) fn goes_on(clip: &Clip, after: &Clip, fps: Fps) -> bool {
    let apart = (after.from - clip.second_at(after.start, fps)).abs();
    clip.source == after.source
        && clip.end() == after.start
        && clip.speed == after.speed
        && clip.ramp().map(|ramp| ramp.later(-clip.length)).as_ref() == after.ramp()
        && (clip.tape, clip.off) == (after.tape, after.off)
        && apart < SAME
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::edit::{Change, cutting};
    use crate::timeline::{Knob, Source};
    use std::collections::BTreeSet;
    use std::time::Duration;

    fn sound(id: u32, start: i64, length: i64, speed: f64) -> Clip {
        let mut clip = Clip::new(ClipId(id), Source::Sound("a".into()), start, length);
        clip.speed = speed;
        clip
    }

    /// At 30, a frame 1600 samples.
    fn cut(clips: Vec<Clip>) -> Timeline {
        let timeline = Timeline::default();
        let row = timeline.rows[1].id;
        let puts: Vec<_> = clips
            .into_iter()
            .map(|clip| Change::Put { row, clip })
            .collect();
        timeline.apply(&puts).unwrap()
    }

    #[test]
    fn a_clip_cut_in_two_is_one_take() {
        let whole = sound(9, 3, 20, 2.0);
        let mut left = whole.clone();
        left.length = 8;
        let mut right = sound(10, 11, 12, 2.0);
        right.from = 16.0 / 30.0;
        let one = takes(&cut(vec![whole]));
        let (two, of) = takes(&cut(vec![left, right.clone()]));
        assert_eq!(one.0, two, "and cutting it lays nothing again");
        assert_eq!(two[0].len, 32_001);
        assert_eq!((of[&ClipId(9)], of[&ClipId(10)]), ((0, 4800), (0, 4800)));
        // From elsewhere in the file, at another speed or with a gap, it is one of its own.
        let apart = |change: &dyn Fn(&mut Clip)| {
            let mut right = right.clone();
            change(&mut right);
            let mut left = sound(9, 3, 8, 2.0);
            left.length = 8;
            takes(&cut(vec![left, right])).0.len()
        };
        assert_eq!(apart(&|_| {}), 1);
        assert_eq!(apart(&|c| c.from += 0.1), 2);
        assert_eq!(apart(&|c| c.speed = 1.9), 2);
        assert_eq!(apart(&|c| c.start += 1), 2);
    }

    /// Keys are on frames of the clip, so the half that is after a cut has its own further down.
    #[test]
    fn a_ramp_cut_in_two_is_one_take_and_another_ramp_is_another() {
        let mut whole = sound(9, 3, 20, 1.0);
        for (at, value) in [(3, 1.0), (15, 2.0)] {
            whole.key(Knob::Speed, at);
            whole.turn(Knob::Speed, at, value);
        }
        let one = cut(vec![whole]);
        let two = one.apply(&cutting(&one, &BTreeSet::new(), 11)).unwrap();
        let (one, cut_in_two) = (takes(&one).0, takes(&two).0);
        assert_eq!((one.len(), &one), (1, &cut_in_two));
        let apart = |change: &dyn Fn(&mut Clip)| {
            let row = &two.rows[1];
            let mut right = row.clips[1].clone();
            change(&mut right);
            let put = Change::Put {
                row: row.id,
                clip: right,
            };
            takes(&two.apply(&[put]).unwrap()).0
        };
        let turned = apart(&|c| c.turn(Knob::Speed, 15, 2.5));
        assert_eq!(turned.len(), 2);
        assert_ne!(turned[0].name(), turned[1].name());
        assert_eq!(apart(&|c| c.set(Knob::Speed, 1.5)).len(), 2);
    }

    #[test]
    fn only_a_clip_at_another_speed_is_laid() {
        for (speed, tape, laid) in [
            (1.0, false, false),
            (-1.0, false, false),
            (0.0, false, false),
            (2.0, false, true),
            (-0.5, false, true),
            (2.0, true, false),
        ] {
            let mut clip = sound(9, 0, 10, speed);
            clip.tape = tape;
            let timeline = cut(vec![clip]);
            assert_eq!(takes(&timeline).0.len() == 1, laid, "{speed} {tape}");
        }
    }

    /// A speed that is dragged is laid once more when the first is done, at the last of them.
    #[test]
    fn what_is_wanted_when_one_is_done_is_what_is_laid_next() {
        let track = Arc::new(Track::from_samples(vec![0.5; RATE as usize]));
        let mut takes = Takes::default();
        let mut started = Vec::new();
        for step in 0..5 {
            takes.want(&cut(vec![sound(9, 0, 10, 1.5 + 0.1 * f64::from(step))]));
            if takes.laying.is_none() {
                takes.follow(|_| Some(&track));
            }
            started.push(takes.laying.as_ref().unwrap().0.speed);
        }
        assert_eq!(started, [1.5; 5]);
        assert!(takes.laying(|_| true) && !takes.laying(|_| false));
        for _ in 0..1000 {
            takes.follow(|_| Some(&track));
            if !takes.laying(|_| true) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let speeds: Vec<f64> = takes.wanted.iter().map(|(take, _)| take.speed).collect();
        assert_eq!(speeds, [1.9]);
        assert!(takes.of(ClipId(9)).is_some());
    }

    /// Two clips that play the same are laid once, and an edit elsewhere lays neither again.
    #[test]
    fn clips_that_play_alike_are_laid_once() {
        let track = Arc::new(Track::from_samples(vec![0.5; RATE as usize]));
        let (one, two) = (sound(9, 0, 10, 1.5), sound(10, 20, 10, 1.5));
        let mut takes = Takes::default();
        takes.want(&cut(vec![one.clone(), two.clone()]));
        takes.follow(|_| Some(&track));
        for _ in 0..1000 {
            if takes.follow(|_| Some(&track)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!takes.laying(|_| true) && takes.laying.is_none());
        takes.want(&cut(vec![one, two, sound(11, 40, 10, 1.0)]));
        assert!(!takes.laying(|_| true));
        // At 30, frame 20 is sample 32000.
        assert_eq!(takes.of(ClipId(9)).unwrap().1, 0);
        assert_eq!(takes.of(ClipId(10)).unwrap().1, 32_000);
    }
}

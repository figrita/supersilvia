// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sound of a timeline: its sound clips, cut together into one stereo mix.
//!
//! [`mix`] is the whole of it, and is pure: a stretch of the timeline in, its samples out. The
//! speakers, a file being made and the analyzer all have their samples from it, so what is
//! heard, what is exported and what a patch reacts to are one sound.
//!
//! **A clip is on whole samples.** It begins on the first sample of its first frame and ends
//! before the first sample of the frame after its last, so two that meet share an edge with no
//! sample between them and none twice. Played as it was recorded a clip's samples come out
//! untouched, so one cut in two is, sample for sample, the one it was.
//!
//! **At another speed it keeps its pitch**, laid from the grains of its take ([`super::takes`]).
//! It goes as tape does, up and down with the speed, where the clip says so, while the timeline is
//! itself going at another speed, and until its grains are there.
//!
//! **Two that overlap cross-fade at equal power**: the one going falls by a cosine while the
//! one coming rises by a sine, so two sounds that are nothing like each other keep one loudness
//! the whole way across. A clip's own fades are straight lines, on top of that.
//!
//! [`Player`] is where the playing of one has got to, a tick at a time, and [`Ear`] is the
//! analysis of it. Both read their files from [`Tracks`].

use super::stretch::Grains;
use super::takes::Takes;
use super::tape::{Stereo, grid};
use super::track::{
    ASLEEP, CONTINUOUS, FASTEST, Listener, Loading, RATE, Read, SLOWEST, Track, between, joined,
    middle, starts,
};
use super::{Analysis, FFT_SIZE};
use crate::timeline::{Clip, ClipId, Fps, Head, Knob, Row, RowKind, Timeline};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Under a sample's rounding: a place this near a whole sample is on it.
const TINY: f64 = 1e-4;

/// A stretch of a timeline, as it is heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    /// Where on the timeline its first sample is, counted in samples.
    pub from: f64,
    /// How far along the timeline each sample goes. 1 plays it.
    pub step: f64,
    /// How many samples it lasts.
    pub len: usize,
}

/// Everything the sound rows of `timeline` play over `stretch`, summed: every clip at its speed
/// and volume, with its fades. A clip `track` has nothing for is silent, and one `grains` has
/// nothing for goes as tape. Those come with the sample of the timeline they begin on.
///
/// The sum is not held under full: what it goes out through does that, once, over everything
/// that is heard with it.
pub fn mix<'a>(
    timeline: &Timeline,
    stretch: Stretch,
    track: impl Fn(&str) -> Option<&'a Track>,
    grains: impl Fn(ClipId) -> Option<(&'a Grains, i64)>,
) -> Vec<Stereo> {
    let mut out = vec![[0.0; 2]; stretch.len];
    let last = stretch.from + stretch.step * stretch.len.saturating_sub(1) as f64;
    let (low, high) = (stretch.from.min(last), stretch.from.max(last));
    let sounds = |row: &&Row| row.kind == RowKind::Sound && !row.off;
    for row in timeline.rows.iter().filter(sounds) {
        let edges = |clip: &Clip| edges(clip, timeline.fps);
        let first = row.clips.partition_point(|c| edges(c).1 <= low);
        for i in first..row.clips.len() {
            if edges(&row.clips[i]).0 > high + TINY {
                break;
            }
            let clip = &row.clips[i];
            let Some(track) = clip.source.asset().and_then(&track) else {
                continue;
            };
            let before = i.checked_sub(1).map(|i| edges(&row.clips[i]).1);
            let after = row.clips.get(i + 1).map(|c| edges(c).0);
            Voice {
                clip,
                fps: timeline.fps,
                over: (before, after),
                grains: grains(clip.id).filter(|_| stretch.step == 1.0),
            }
            .sing(track, stretch, &mut out);
        }
    }
    out
}

/// Where a clip starts and ends, in samples of the timeline.
fn edges(clip: &Clip, fps: Fps) -> (f64, f64) {
    let at = |frame| fps.seconds(frame) * f64::from(RATE);
    (at(clip.start), at(clip.end()))
}

/// One clip in the mix.
struct Voice<'a> {
    clip: &'a Clip,
    fps: Fps,
    /// Where the clip before it ends and the one after it starts, in samples of the timeline.
    over: (Option<f64>, Option<f64>),
    /// What it is laid from, and the sample of the timeline that begins on.
    grains: Option<(&'a Grains, i64)>,
}

impl Voice<'_> {
    fn sing(&self, track: &Track, stretch: Stretch, out: &mut [Stereo]) {
        let (start, end) = edges(self.clip, self.fps);
        let place = |i: usize| stretch.from + stretch.step * i as f64;
        let on = |i: &usize| (start..end).contains(&(place(*i) + TINY));
        let Some(first) = (0..out.len()).find(on) else {
            return;
        };
        let len = (first..out.len()).take_while(on).count();
        let Some(sound) = self.sound(track, stretch.step, place(first), len) else {
            return;
        };
        // One that moves is asked for at each sample.
        let still = !self.clip.curves.contains_key(&Knob::Volume);
        let volume = still.then(|| self.clip.knob_at(Knob::Volume, 0.0));
        for (i, (to, s)) in out[first..first + len].iter_mut().zip(sound).enumerate() {
            let gain = self.gain(place(first + i), volume);
            to[0] += s[0] * gain;
            to[1] += s[1] * gain;
        }
    }

    /// Its samples as they come, `len` of them from `place` on the timeline, each `step` on from
    /// the last. Nothing where it is held.
    fn sound(&self, track: &Track, step: f64, place: f64, len: usize) -> Option<Vec<Stereo>> {
        if let Some((grains, start)) = self.grains {
            let at = usize::try_from((place + TINY).floor() as i64 - start).unwrap_or(0);
            return Some(grains.read(&|at, len| track.stretch(at, len, None), at, len));
        }
        // Samples of the track to one of the clock.
        let rate = step * self.clip.speed;
        if rate.abs() < SLOWEST {
            return None;
        }
        let from = self.source(place, rate);
        let moves = self.clip.ramp().is_some();
        let at = |i: usize| {
            if moves {
                self.source(place + step * i as f64, rate)
            } else {
                from + rate * i as f64
            }
        };
        let last = at(len - 1);
        let low = (from.min(last) + TINY).floor() as i64 - 1;
        let high = (from.max(last) + TINY).floor() as i64 + 3;
        let near = track.stretch(low, (high - low) as usize, None);
        let each = (0..len).map(|i| {
            let at = at(i) + TINY;
            let whole = at.floor();
            let k = (whole as i64 - low) as usize;
            between(&near[k - 1..k + 3], (at - whole) as f32)
        });
        Some(each.collect())
    }

    /// The sample of the track at `place` on the timeline, where it goes by at `rate`.
    fn source(&self, place: f64, rate: f64) -> f64 {
        let (start, _) = edges(self.clip, self.fps);
        let (from, speed) = (self.clip.from * f64::from(RATE), self.clip.speed);
        let gone = place - start;
        let frame = self.fps.seconds(1) * f64::from(RATE);
        if self.clip.ramp().is_some() {
            // The other way round as below, a frame and a sample being as long as they are there.
            let back = if speed < 0.0 {
                -rate.min(0.0) - frame
            } else {
                0.0
            };
            let second = self.clip.second_in((gone + back) / frame, self.fps);
            return second * f64::from(RATE);
        }
        if speed < 0.0 {
            // A frame played backwards begins at the end of what it shows, and so does a sample.
            return from + (frame - gone) * speed.abs() + rate.min(0.0);
        }
        let at = from + gone * speed;
        if (rate - 1.0).abs() < 1e-12 {
            // As it was recorded, on the track's own samples. The edge of the rounding is off
            // the half, where a cut's own arithmetic would land on either side of it.
            (at + 0.5 - TINY).floor()
        } else {
            at
        }
    }

    /// How loud it is at `place` on the timeline, at `volume` where that holds still.
    fn gain(&self, place: f64, volume: Option<f32>) -> f32 {
        let (start, end) = edges(self.clip, self.fps);
        let into = (place - start) / f64::from(RATE) * self.fps.rate();
        // Under a frame's rounding, so a volume that steps does it on the key's own sample.
        let moved = || self.clip.knob_at(Knob::Volume, into + 1e-7);
        let volume = volume.unwrap_or_else(moved);
        let mut gain = f64::from(volume) * self.clip.faded(into);
        let across = |from: f64, to: f64| ((place - from) / (to - from)).clamp(0.0, 1.0);
        let quarter = std::f64::consts::FRAC_PI_2;
        if let Some(before) = self.over.0.filter(|e| *e > start) {
            gain *= (across(start, before) * quarter).sin();
        }
        if let Some(after) = self.over.1.filter(|s| *s < end) {
            gain *= (across(after, end) * quarter).cos();
        }
        gain as f32
    }
}

/// How long until a file that could not be read is tried again.
const AGAIN: Duration = Duration::from_secs(2);

/// The files a timeline's sounds are read from, each decoded once, off the thread, and the grains
/// of those that keep their pitch.
#[derive(Default)]
pub struct Tracks {
    held: BTreeMap<String, Held>,
    takes: Takes,
    of: Option<Arc<Timeline>>,
    /// A file of it is on its way into the project, and is not held yet.
    coming: bool,
    cache: PathBuf,
    /// How many had landed at the last look.
    landed: usize,
}

struct Held {
    track: Loading,
    since: Instant,
    /// Why it could not be read, kept while it is tried again.
    fault: Option<String>,
}

impl Held {
    fn new(track: Loading) -> Self {
        Self {
            track,
            since: Instant::now(),
            fault: None,
        }
    }
}

impl Tracks {
    /// Hold what `timeline` plays and let go of what it no longer does. True where what is
    /// heard may have changed: the timeline did, or a file or a take's grains have landed.
    /// `resolve` has no path for a file that is on its way into the project.
    pub fn follow(
        &mut self,
        timeline: &Arc<Timeline>,
        resolve: &dyn Fn(&str) -> Option<PathBuf>,
        cache: &Path,
    ) -> bool {
        let moved = self.cache != cache;
        if moved {
            self.held.clear();
            cache.clone_into(&mut self.cache);
        }
        let new = moved || (self.of.as_ref()).is_none_or(|of| !Arc::ptr_eq(of, timeline));
        let start = |file: &str| Some(Loading::start(resolve(file)?, cache.to_path_buf()));
        if new || self.coming {
            let sounds = timeline.rows.iter().filter(|r| r.kind == RowKind::Sound);
            let clips = sounds.flat_map(|row| &row.clips);
            let files: BTreeSet<&str> = clips.filter_map(|c| c.source.asset()).collect();
            self.held.retain(|file, _| files.contains(file.as_str()));
            self.coming = false;
            for file in files {
                if self.held.contains_key(file) {
                    continue;
                }
                match start(file) {
                    Some(track) => {
                        self.held.insert(file.to_owned(), Held::new(track));
                    }
                    None => self.coming = true,
                }
            }
        }
        if new {
            self.takes.want(timeline);
            self.of = Some(Arc::clone(timeline));
        }
        for (file, held) in &mut self.held {
            match held.track.landed() {
                Some(Ok(_)) => held.fault = None,
                Some(Err(e)) => {
                    held.fault = Some(e.clone());
                    // It may be there by now: a drive plugged in, a file put back.
                    if held.since.elapsed() > AGAIN
                        && let Some(track) = start(file)
                    {
                        (held.track, held.since) = (track, Instant::now());
                    }
                }
                None => {}
            }
        }
        let landed = |held: &&Held| matches!(held.track.landed(), Some(Ok(_)));
        let landed = self.held.values().filter(landed).count();
        let laid = self.takes.follow(|file| here(&self.held, file));
        new | laid | (std::mem::replace(&mut self.landed, landed) != landed)
    }

    /// What of `timeline` they play over `stretch`.
    fn mix(&self, timeline: &Timeline, stretch: Stretch) -> Vec<Stereo> {
        let track = |file: &str| here(&self.held, file).map(AsRef::as_ref);
        mix(timeline, stretch, track, |clip| self.takes.of(clip))
    }

    /// Whether what is heard is not yet what it will be: a file is being read, or the grains of
    /// one worked out. What a render waits for.
    pub fn waiting(&self) -> bool {
        self.loading() || self.takes.laying(|file| here(&self.held, file).is_some())
    }

    /// Whether a file is still being decoded, and so is silent for now. One that could not be
    /// read before is not waited for again.
    pub fn loading(&self) -> bool {
        let loading = |held: &Held| held.track.landed().is_none() && held.fault.is_none();
        self.held.values().any(loading)
    }

    /// Whether there is nothing to play.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The files that could not be read, and why.
    pub fn faults(&self) -> impl Iterator<Item = (&str, &str)> {
        let held = self.held.iter();
        held.filter_map(|(file, held)| Some((file.as_str(), held.fault.as_deref()?)))
    }
}

/// `file`'s samples, once they are here.
fn here<'a>(held: &'a BTreeMap<String, Held>, file: &str) -> Option<&'a Arc<Track>> {
    held.get(file)?.track.landed()?.as_ref().ok()
}

/// When and where a timeline is, for [`Player::play`].
#[derive(Debug, Clone, Copy)]
pub struct Now {
    /// The show's clock, in seconds.
    pub elapsed: f64,
    pub head: Head,
    /// The timeline or its files are not what they were at the last play, so the sound may
    /// not follow on.
    pub changed: bool,
    /// It is being rendered: every moment is played, however far from the last.
    pub rendering: bool,
}

/// Where the playing of a timeline has got to.
///
/// What it plays is the timeline between where it was and where it is, over the time that went
/// by, as a file's is ([`super::track::Reader::play`]): a scrub sounds like tape, a jump lands
/// and plays on, and one that stands still is silent. Going round a loop and running into the
/// end are playing on, to the sample.
#[derive(Debug, Default)]
pub struct Player {
    was: Option<Was>,
}

#[derive(Debug, Clone, Copy)]
struct Was {
    elapsed: f64,
    at: f64,
    playing: bool,
    /// Seconds of the timeline a second.
    speed: f64,
    /// The timeline's sample less the clock's, while it plays: held, so arithmetic a hair
    /// either side of a half never leaves one out or plays one twice.
    lead: Option<i64>,
    /// The last sample played.
    last: Stereo,
}

impl Player {
    /// The next play starts afresh, with nothing of what was playing before it.
    pub fn rewind(&mut self) {
        self.was = None;
    }

    /// The sound from where it was to where it is, and the sample of the clock it starts on.
    /// Nothing where no time has gone by, or so much that it was asleep.
    pub fn play(
        &mut self,
        timeline: &Timeline,
        now: Now,
        tracks: &Tracks,
    ) -> Option<(i64, Vec<Stereo>)> {
        let mut next = Was {
            elapsed: now.elapsed,
            at: now.head.at,
            playing: now.head.playing,
            speed: 1.0,
            lead: None,
            last: [0.0; 2],
        };
        let Some(was) = self.was else {
            self.was = Some(next);
            return None;
        };
        (next.speed, next.last) = (was.speed, was.last);
        let gone = now.elapsed - was.elapsed;
        if gone == 0.0 {
            // The same moment again: a render waiting for a picture.
            return None;
        }
        if gone < 0.0 || (gone > ASLEEP && !now.rendering) {
            self.pass(now);
            return None;
        }
        let (first, end) = (grid(was.elapsed), grid(now.elapsed));
        let len = usize::try_from(end - first).unwrap_or(0);
        let read = |from, step, len| tracks.mix(timeline, Stretch { from, step, len });
        let way = Way::between(timeline, &was, now.head, gone);
        let rate = f64::from(RATE);
        // Where the clock's sample `at` is on the timeline, on its samples.
        let lead_at = |position: f64, elapsed: f64, held: Option<i64>| {
            let lead = (position - elapsed) * rate;
            held.filter(|held| (lead - *held as f64).abs() < 1.5)
                .unwrap_or_else(|| (lead + 0.5 - TINY).floor() as i64)
        };
        let mut broken = now.changed;
        let sound = match way {
            Way::Stood => {
                next.speed = 0.0;
                vec![[0.0; 2]; len]
            }
            Way::Played | Way::Round(..) | Way::Out(_) => {
                next.speed = if matches!(way, Way::Out(_)) { 0.0 } else { 1.0 };
                let lead = lead_at(was.at, was.elapsed, was.lead);
                let from = first + lead;
                next.lead = Some(lead);
                match way {
                    Way::Round(start, over) => {
                        let mut out = Vec::with_capacity(len);
                        let mut at = from;
                        while out.len() < len {
                            let most = usize::try_from(over - at).unwrap_or(0);
                            let run = most.min(len - out.len());
                            out.extend(read(at as f64, 1.0, run));
                            if out.len() < len {
                                at = start;
                                next.lead = Some(start - (first + out.len() as i64));
                                if over <= start {
                                    out.resize(len, [0.0; 2]);
                                }
                            }
                        }
                        out
                    }
                    Way::Out(over) => {
                        let run = usize::try_from(over - from).unwrap_or(0).min(len);
                        let mut out = read(from as f64, 1.0, run);
                        let last = out.last().copied().unwrap_or(was.last);
                        out.extend(joined(vec![[0.0; 2]; len - run], last, true));
                        out
                    }
                    _ => read(from as f64, 1.0, len),
                }
            }
            Way::Put if (was.speed - 1.0).abs() < SLOWEST => {
                broken = true;
                let lead = lead_at(now.head.at, now.elapsed, None);
                next.lead = Some(lead);
                read((first + lead) as f64, 1.0, len)
            }
            Way::Put | Way::Dragged(_) => {
                let (from, speed) = match way {
                    Way::Dragged(speed) => (was.at, speed),
                    _ => (now.head.at - was.speed * gone, was.speed),
                };
                broken |= matches!(way, Way::Put);
                next.speed = speed;
                let into = first as f64 - was.elapsed * rate;
                if speed.abs() < SLOWEST {
                    vec![[0.0; 2]; len]
                } else {
                    read(from * rate + into * speed, speed, len)
                }
            }
        };
        // Running out has its own end, and eased there.
        let began = !matches!(way, Way::Out(_)) && starts(was.speed, next.speed);
        let sound = joined(sound, was.last, broken || began);
        next.last = sound.last().copied().unwrap_or(was.last);
        self.was = Some(next);
        Some((first, sound))
    }

    /// Where it is, with nothing played: nobody is listening. The next play starts from
    /// silence.
    pub fn pass(&mut self, now: Now) {
        self.was = Some(Was {
            elapsed: now.elapsed,
            at: now.head.at,
            playing: now.head.playing,
            speed: 0.0,
            lead: None,
            last: [0.0; 2],
        });
    }
}

/// How a timeline got from one tick's place to the next's.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// It did not move.
    Stood,
    /// It played on.
    Played,
    /// It played into the end of its loop and on from the start of it: both, in samples.
    Round(i64, i64),
    /// It played into its end, in samples, and stopped.
    Out(i64),
    /// A hand moved it, at so many seconds a second.
    Dragged(f64),
    /// It was put somewhere else.
    Put,
}

impl Way {
    fn between(timeline: &Timeline, was: &Was, head: Head, gone: f64) -> Self {
        // A sample or so.
        const NEAR: f64 = 3e-5;
        let near = |a: f64, b: f64| (a - b).abs() < NEAR;
        let moved = head.at - was.at;
        if moved == 0.0 && !head.playing {
            return Self::Stood;
        }
        if near(moved, gone) {
            return Self::Played;
        }
        let fps = timeline.fps;
        // Whether playing on from where it was goes past `end`.
        let passes = |end: f64| was.at < end + NEAR && was.at + gone > end - NEAR;
        let (from, to) = timeline.span();
        let (start, end) = (fps.seconds(from), fps.seconds(to));
        if timeline.looping && head.playing && end > start && passes(end) {
            let left = (was.at + gone - end).max(0.0) % (end - start);
            if near(head.at, start + left) {
                return Self::Round(grid(start), grid(end));
            }
        }
        // It stops on the last frame it plays, having played all of it.
        let last = fps.frame(head.at);
        let end = fps.seconds(last + 1);
        if was.playing && !head.playing && near(head.at, fps.seconds(last)) && passes(end) {
            return Self::Out(grid(end));
        }
        if moved == 0.0 {
            return Self::Stood;
        }
        let speed = moved / gone;
        if speed.abs() > FASTEST {
            Self::Put
        } else {
            Self::Dragged(speed)
        }
    }
}

/// The analysis of a timeline's sound, for the Main Input: what a file's is
/// ([`super::track::Reader::advance_to`]), of the mix.
#[derive(Default)]
pub struct Ear {
    /// For the bands and the levels.
    pub listener: Listener,
    at: Option<f64>,
    last: Analysis,
}

impl Ear {
    /// The next read is a jump, however near it lands.
    pub fn rewind(&mut self) {
        self.at = None;
    }

    /// The last read's analysis.
    pub fn last(&self) -> &Analysis {
        &self.last
    }

    /// What passed between where the timeline was and where it is. Going round its loop is
    /// passing on, so the beat a loop starts with is one.
    pub fn hear(&mut self, timeline: &Timeline, head: Head, tracks: &Tracks) -> Read {
        let read = |from: i64, len: i64| -> Vec<f32> {
            let stretch = Stretch {
                from: from as f64,
                step: 1.0,
                len: usize::try_from(len).unwrap_or(0),
            };
            let sound = tracks.mix(timeline, stretch);
            sound.into_iter().map(middle).collect()
        };
        let to = grid(head.at);
        let (from, end) = timeline.span();
        let (from, end) = (timeline.fps.seconds(from), timeline.fps.seconds(end));
        let read = match self.at.replace(head.at) {
            Some(was) if (0.0..=CONTINUOUS).contains(&(head.at - was)) => {
                self.listener.follow(&read(grid(was), to - grid(was)))
            }
            Some(was)
                if timeline.looping
                    && head.playing
                    && (from..=end).contains(&was)
                    && head.at >= from
                    && end - was + head.at - from <= CONTINUOUS =>
            {
                let mut sound = read(grid(was), grid(end) - grid(was));
                sound.extend(read(grid(from), to - grid(from)));
                self.listener.follow(&sound)
            }
            _ => {
                let window = i64::try_from(FFT_SIZE).unwrap_or(0);
                self.listener.land(&read(to - window, window))
            }
        };
        self.last = read.analysis;
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::curve::{Curve, Ease, Key};
    use crate::timeline::edit::{Change, cutting};
    use crate::timeline::{ClipId, Source};

    /// A second of the clock.
    const SECOND: usize = RATE as usize;

    /// A track where every sample is a number of its own: sample `n` is `n` steps of 1/32768 on
    /// the left, and that below zero on the right.
    fn counted(len: usize) -> Track {
        let step = |n: usize| (n % 30_000) as f32 / 32768.0;
        Track::from_stereo((0..len).map(|n| [step(n), -step(n)]).collect())
    }

    /// Which sample of [`counted`] this is.
    fn count(s: Stereo) -> i64 {
        assert!(
            (s[0] + s[1]).abs() < 1e-6,
            "the two sides are one moment: {s:?}"
        );
        (f64::from(s[0]) * 32768.0).round() as i64
    }

    fn sound(id: u32, start: i64, length: i64) -> Clip {
        Clip::new(ClipId(id), Source::Sound("a".into()), start, length)
    }

    /// A timeline at 30, a frame 1600 samples, with `clips` on its sound row.
    fn cut(clips: Vec<Clip>) -> Timeline {
        let timeline = Timeline::default();
        let row = timeline.rows[1].id;
        let puts: Vec<_> = clips
            .into_iter()
            .map(|clip| Change::Put { row, clip })
            .collect();
        timeline.apply(&puts).unwrap()
    }

    fn all(timeline: &Timeline, track: &Track, from: i64, len: usize) -> Vec<Stereo> {
        let stretch = Stretch {
            from: from as f64,
            step: 1.0,
            len,
        };
        mix(timeline, stretch, |_| Some(track), |_| None)
    }

    #[test]
    fn a_clip_starts_and_ends_on_its_own_samples() {
        let track = counted(SECOND);
        let mut clip = sound(9, 2, 3);
        clip.from = 0.25;
        let out = all(&cut(vec![clip]), &track, 0, 10_000);
        // Frame 2 is sample 3200, and 3 frames are 4800. 0.25 s in is sample 12000.
        assert_eq!(out[3199], [0.0; 2]);
        assert_eq!(count(out[3200]), 12_000);
        assert_eq!(count(out[7999]), 16_799);
        assert_eq!(out[8000], [0.0; 2]);
    }

    #[test]
    fn a_clip_cut_in_two_is_the_same_samples() {
        let track = counted(2 * SECOND);
        for (rate, speed) in [(30, 1.0), (30, -1.0), (30, 2.0), (24, 0.7), (30, -1.5)] {
            let fps = if speed == 0.7 {
                Fps::ntsc(rate)
            } else {
                Fps::whole(rate)
            };
            let mut whole = sound(9, 3, 20);
            (whole.from, whole.speed) = (if speed < 0.0 { 1.4 } else { 0.1 }, speed);
            whole.set(Knob::Volume, 0.5);
            let mut left = whole.clone();
            left.length = 8;
            let mut right = whole.clone();
            (right.id, right.start, right.length) = (ClipId(10), 11, 12);
            right.from = whole.second_at(11, fps);
            let at = |clips| {
                let mut timeline = cut(clips);
                timeline.fps = fps;
                all(&timeline, &track, 0, 50_000)
            };
            let (one, two) = (at(vec![whole]), at(vec![left, right]));
            assert!(one.iter().any(|s| s[0] > 0.1));
            for (i, (a, b)) in one.iter().zip(&two).enumerate() {
                let off = (a[0] - b[0]).abs();
                let exact = if speed == 1.0 { 0.0 } else { 1e-5 };
                assert!(off <= exact, "sample {i} at {speed}: {a:?} and {b:?}");
            }
        }
    }

    /// `clip` with these keys of its speed, each left smoothly but for the last.
    fn ramped(mut clip: Clip, keys: &[(i64, f32)]) -> Clip {
        let keys = keys.iter().map(|(at, value)| Key {
            at: *at,
            value: *value,
            ease: Ease::Smooth,
        });
        let curve = Curve::try_from(keys.collect::<Vec<_>>()).unwrap();
        clip.speed = clip.speed.signum();
        clip.curves.insert(Knob::Speed, curve);
        clip
    }

    /// A click every quarter of a second, each a short burst that is loudest where it begins.
    fn clicks(seconds: usize) -> Track {
        let burst = |n: usize| {
            let into = n % (SECOND / 4);
            if into < 600 {
                0.9 * (-(into as f32) / 100.0).exp()
            } else {
                0.0
            }
        };
        Track::from_samples((0..seconds * SECOND).map(burst).collect())
    }

    /// Through a ramp each click is with the picture of it: on tape to the sample, and at its own
    /// pitch as near as a grain is taken, a click played backwards being the end of its own.
    /// A frame is 1600 samples.
    #[test]
    fn a_click_in_a_ramp_is_with_the_picture_of_it() {
        let track = Arc::new(clicks(8));
        let ramp = [
            (0, 1.0),
            (30, 2.0),
            (45, 2.0),
            (75, 0.5),
            (90, 0.5),
            (110, 1.5),
        ];
        for (from, speed) in [(0.6, 1.0), (6.0, -1.0)] {
            let given = if speed < 0.0 { 1500 } else { 650 };
            for (tape, near) in [(true, 3), (false, given)] {
                let mut clip = sound(9, 4, 120);
                (clip.from, clip.speed, clip.tape) = (from, speed, tape);
                let clip = ramped(clip, &ramp);
                let timeline = Arc::new(cut(vec![clip.clone()]));
                let mut takes = Takes::default();
                takes.want(&timeline);
                while takes.laying(|_| true) {
                    takes.follow(|_| Some(&track));
                    std::thread::sleep(Duration::from_millis(1));
                }
                let stretch = Stretch {
                    from: 0.0,
                    step: 1.0,
                    len: 124 * 1600,
                };
                assert_eq!(takes.of(ClipId(9)).is_none(), tape);
                let out = mix(&timeline, stretch, |_| Some(&track), |id| takes.of(id));
                let mut heard = 0;
                for click in 0..32 {
                    let second = f64::from(click) * 0.25;
                    let into = clip.into_at(second, timeline.fps).unwrap();
                    // One played backwards begins a frame after the picture it ends.
                    let into = if speed < 0.0 { into + 1.0 } else { into };
                    if !(1.0..119.0).contains(&into) {
                        continue;
                    }
                    let at = ((4.0 + into) * 1600.0) as usize;
                    let around = at - 2000..at + 2000;
                    let loud = around.max_by(|a, b| out[*a][0].abs().total_cmp(&out[*b][0].abs()));
                    let off = loud.unwrap().abs_diff(at);
                    assert!(off <= near, "{click} is {off} off, {speed} {tape}");
                    heard += 1;
                }
                assert!(heard >= 18, "{heard}");
            }
        }
    }

    /// Sample for sample but for the rounding, on tape and at its own pitch.
    #[test]
    fn a_ramp_cut_in_two_is_the_same_sound() {
        let track = counted(4 * SECOND);
        for speed in [1.0, -1.0] {
            let mut whole = sound(9, 3, 40);
            (whole.from, whole.speed, whole.tape) = (1.5, speed, true);
            let whole = ramped(whole, &[(0, 2.0), (20, 0.4), (38, 1.7)]);
            let one = cut(vec![whole]);
            let two = one.apply(&cutting(&one, &BTreeSet::new(), 17)).unwrap();
            assert_eq!(two.clips().count(), 2);
            let [one, two] = [one, two].map(|timeline| all(&timeline, &track, 0, 70_000));
            assert!(one.iter().any(|s| s[0] > 0.1));
            for (i, (a, b)) in one.iter().zip(&two).enumerate() {
                assert!((a[0] - b[0]).abs() < 1e-5, "sample {i}: {a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn a_sound_goes_backwards_from_its_end_and_twice_as_fast() {
        let track = counted(SECOND);
        // Backwards over frames 0 to 4 of the source: the first frame it is on is the fourth.
        let mut back = sound(9, 0, 5);
        (back.from, back.speed) = (4.0 / 30.0, -1.0);
        let out = all(&cut(vec![back]), &track, 0, 8000);
        for i in [0, 1, 1599, 1600, 7998, 7999] {
            assert_eq!(count(out[i]), 7999 - i as i64, "sample {i}");
        }
        let mut fast = sound(9, 0, 5);
        fast.speed = 2.0;
        let out = all(&cut(vec![fast]), &track, 0, 8000);
        for i in [0, 1, 4000, 7999] {
            assert_eq!(count(out[i]), 2 * i as i64, "sample {i}");
        }
        let mut held = sound(9, 0, 5);
        (held.from, held.speed) = (0.3, 0.0);
        let out = all(&cut(vec![held]), &track, 0, 8000);
        assert!(out.iter().all(|s| *s == [0.0; 2]), "a held clip is silent");
    }

    #[test]
    fn two_that_overlap_cross_at_equal_power() {
        // One clip is all on the left and the other all on the right.
        let ones = |side: usize| {
            let one: Stereo = std::array::from_fn(|s| f32::from(u8::from(s == side)));
            Track::from_stereo(vec![one; SECOND])
        };
        let (left, right) = (ones(0), ones(1));
        let mut next = sound(10, 6, 10);
        next.source = Source::Sound("b".into());
        // Frames 6 to 10 are both: samples 9600 to 16000.
        let timeline = cut(vec![sound(9, 0, 10), next]);
        let stretch = Stretch {
            from: 0.0,
            step: 1.0,
            len: 20_000,
        };
        let track = |file: &str| Some(if file == "a" { &left } else { &right });
        let out = mix(&timeline, stretch, track, |_| None);
        assert_eq!(out[9599], [1.0, 0.0]);
        assert_eq!(out[16_000], [0.0, 1.0]);
        for (i, [a, b]) in out.iter().enumerate().take(16_000).skip(9600) {
            assert!(
                (a * a + b * b - 1.0).abs() < 1e-5,
                "sample {i}: {a} and {b}"
            );
        }
        // Half way, each is at the root of a half.
        assert!(
            (out[12_800][0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4,
            "{:?}",
            out[12_800]
        );
        // A quarter of the way, cos and sin of an eighth of a turn's half.
        assert!(
            (out[11_200][0] - 0.923_880).abs() < 1e-4,
            "{:?}",
            out[11_200]
        );
        assert!(
            (out[11_200][1] - 0.382_683).abs() < 1e-4,
            "{:?}",
            out[11_200]
        );
    }

    #[test]
    fn a_clip_has_its_volume_and_its_fades() {
        let ones = Track::from_samples(vec![1.0; SECOND]);
        let mut clip = sound(9, 0, 10);
        clip.fade = (4, 2);
        clip.set(Knob::Volume, 0.5);
        let out = all(&cut(vec![clip.clone()]), &ones, 0, 16_001);
        let at = |i: usize| out[i][0];
        assert_eq!(at(0), 0.0);
        assert!((at(3200) - 0.25).abs() < 1e-4, "half in: {}", at(3200));
        assert!((at(6400) - 0.5).abs() < 1e-4, "all in: {}", at(6400));
        assert!((at(14_400) - 0.25).abs() < 1e-4, "half out: {}", at(14_400));
        assert_eq!(at(16_000), 0.0);
        // A volume that moves in a straight line from 0 at the start to 1 ten frames on.
        clip.fade = (0, 0);
        let keys = [(0, 0.0), (10, 1.0)].map(|(at, value)| crate::timeline::curve::Key {
            at,
            value,
            ease: crate::timeline::curve::Ease::Straight,
        });
        clip.knobs.clear();
        clip.curves
            .insert(Knob::Volume, keys.to_vec().try_into().unwrap());
        let out = all(&cut(vec![clip]), &ones, 0, 16_000);
        for i in [0, 800, 4000, 12_000] {
            let want = i as f32 / 16_000.0;
            assert!((out[i][0] - want).abs() < 1e-4, "sample {i}: {}", out[i][0]);
        }
    }

    #[test]
    fn rows_are_summed_and_one_that_is_off_is_not_heard() {
        let ones = Track::from_samples(vec![0.25; SECOND]);
        let mut timeline = cut(vec![sound(9, 0, 10)]);
        let mut second = timeline.rows[1].clone();
        (second.id, second.clips[0].id) = (crate::timeline::RowId(50), ClipId(51));
        timeline.rows.push(second);
        assert_eq!(all(&timeline, &ones, 100, 1), [[0.5; 2]]);
        timeline.rows[2].off = true;
        assert_eq!(all(&timeline, &ones, 100, 1), [[0.25; 2]]);
    }

    /// A timeline playing for real, a tick at a time.
    struct Show {
        timeline: Timeline,
        tracks: Tracks,
        player: Player,
        elapsed: f64,
        at: f64,
        playing: bool,
        /// Everything it has played.
        out: Vec<Stereo>,
        first: Option<i64>,
    }

    impl Show {
        fn new(timeline: Timeline, track: Track) -> Self {
            let mut tracks = Tracks::default();
            tracks
                .held
                .insert("a".into(), Held::new(Loading::ready(track)));
            Self {
                timeline,
                tracks,
                player: Player::default(),
                elapsed: 10.0,
                at: 0.0,
                playing: true,
                out: Vec::new(),
                first: None,
            }
        }

        /// A tick after `gone` seconds, with the head at `at`.
        fn tick(&mut self, gone: f64, at: f64) {
            self.elapsed += gone;
            self.at = at;
            let now = Now {
                elapsed: self.elapsed,
                head: Head {
                    at,
                    playing: self.playing,
                },
                changed: false,
                rendering: false,
            };
            if let Some((first, sound)) = self.player.play(&self.timeline, now, &self.tracks) {
                let next = self.first.get_or_insert(first);
                assert_eq!(*next, first, "no sample missed and none twice");
                *next += sound.len() as i64;
                self.out.extend(sound);
            }
        }
    }

    /// How many times a second one side goes from under zero to over it.
    fn pitch(sound: &[Stereo]) -> f64 {
        let ups = sound.windows(2).filter(|w| w[0][0] < 0.0 && w[1][0] >= 0.0);
        ups.count() as f64 * f64::from(RATE) / sound.len() as f64
    }

    #[test]
    fn at_twice_the_speed_a_note_is_the_same_note_and_a_cut_in_it_is_not_heard() {
        let note = |n: usize| (std::f64::consts::TAU * 440.0 * n as f64 / 48_000.0).sin() as f32;
        let track = || Track::from_samples((0..2 * SECOND).map(note).collect());
        let mut whole = sound(9, 0, 20);
        whole.speed = 2.0;
        let mut left = whole.clone();
        left.length = 7;
        let mut right = whole.clone();
        (right.id, right.start, right.length) = (ClipId(10), 7, 13);
        right.from = 14.0 / 30.0;
        // Frames 0 to 20 are 32000 samples.
        let stretch = Stretch {
            from: 0.0,
            step: 1.0,
            len: 32_000,
        };
        let show = |clips| {
            let mut show = Show::new(cut(clips), track());
            let timeline = Arc::new(show.timeline.clone());
            let at_first = show.tracks.mix(&timeline, stretch);
            while show
                .tracks
                .follow(&timeline, &|_| Some(PathBuf::new()), Path::new(""))
                || show.tracks.waiting()
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            (at_first, show.tracks.mix(&timeline, stretch), show)
        };
        let (at_first, one, mut playing) = show(vec![whole.clone()]);
        assert!((pitch(&at_first) - 880.0).abs() < 3.0, "tape meanwhile");
        assert!((pitch(&one) - 440.0).abs() < 3.0, "{}", pitch(&one));
        assert_eq!(show(vec![left, right]).1, one);
        whole.tape = true;
        assert!((pitch(&show(vec![whole]).1) - 880.0).abs() < 3.0);
        // Dragged at half the timeline's speed it is a tape at the file's own.
        playing.tick(0.0, 0.1);
        playing.playing = false;
        for i in 1..=12 {
            playing.tick(1.0 / 60.0, 0.1 + f64::from(i) / 120.0);
        }
        // A fifth of a second, less where it began: to within one time over in so many samples.
        let heard = &playing.out[1000..];
        assert!((pitch(heard) - 440.0).abs() < 6.0, "{}", pitch(heard));
        // And at the timeline's own speed over again it is as it was mixed.
        playing.out.clear();
        (playing.playing, playing.first) = (true, None);
        playing.tick(1.0, 0.1);
        for i in 1..=12 {
            playing.tick(1.0 / 60.0, 0.1 + f64::from(i) / 60.0);
        }
        assert_eq!(playing.out[1000..], one[4800 + 1000..4800 + 9600]);
    }

    #[test]
    fn a_tick_at_a_time_is_the_same_as_all_at_once() {
        let timeline = cut(vec![sound(9, 1, 12), {
            let mut b = sound(10, 13, 10);
            b.from = 12.0 / 30.0;
            b
        }]);
        let whole = all(&timeline, &counted(SECOND), 0, 30_000);
        let mut show = Show::new(timeline, counted(SECOND));
        show.tick(0.0, 0.0);
        for i in 1..40 {
            // Ticks as uneven as a screen's.
            let at = f64::from(i) / 60.0 + if i % 3 == 0 { 0.002 } else { 0.0 };
            show.tick(at - show.at, at);
        }
        assert!(show.out.len() > 29_000);
        for (i, (a, b)) in show.out.iter().zip(&whole).enumerate() {
            assert_eq!(a, b, "sample {i}");
        }
    }

    #[test]
    fn a_loop_plays_to_its_last_sample_and_on_from_its_first() {
        let mut timeline = cut(vec![sound(9, 0, 10)]);
        timeline.looping = true;
        timeline.range = Some((2, 8));
        // Samples 3200 to 12800, a fifth of a second.
        let mut show = Show::new(timeline, counted(SECOND));
        let step = 1.0 / 60.0;
        show.tick(0.0, 0.25);
        // The third tick would be at 0.3, which is 0.0333 past the loop's end at 0.2667.
        show.tick(step, 0.25 + step - 0.2);
        show.tick(step, 0.25 + 2.0 * step - 0.2);
        let got: Vec<i64> = show.out.iter().map(|s| count(*s)).collect();
        let want: Vec<i64> = (12_000..12_800).chain(3200..4000).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn it_plays_its_last_frame_out_and_is_silent() {
        let ones = Track::from_samples(vec![0.5; SECOND]);
        let mut show = Show::new(cut(vec![sound(9, 0, 10)]), ones);
        // The end is at 1/3 s; it stops on frame 9, at 0.3.
        show.tick(0.0, 0.325);
        show.playing = false;
        show.tick(1.0 / 60.0, 0.3);
        show.tick(1.0 / 60.0, 0.3);
        // From 0.325 to the end is 400 samples.
        assert_eq!(show.out[399], [0.5; 2]);
        assert!(
            show.out[401][0] < 0.5 && show.out[401][0] > 0.4,
            "eased away"
        );
        assert!(show.out[500..].iter().all(|s| *s == [0.0; 2]));
    }

    #[test]
    fn a_jump_lands_without_a_click_and_a_pause_is_silent() {
        let ones = Track::from_samples(
            (0..SECOND)
                .map(|i| if i < 24_000 { 0.5 } else { -0.5 })
                .collect(),
        );
        let mut show = Show::new(cut(vec![sound(9, 0, 30)]), ones);
        let step = 1.0 / 60.0;
        show.tick(0.0, 0.1);
        show.tick(step, 0.1 + step);
        show.tick(step, 0.8);
        show.playing = false;
        show.tick(step, 0.8);
        show.tick(step, 0.8);
        assert_eq!(show.out[799], [0.5; 2]);
        assert_eq!(
            show.out[1599], [-0.5; 2],
            "it plays on from where it landed"
        );
        let steepest = show.out.windows(2).map(|w| (w[1][0] - w[0][0]).abs());
        assert!(steepest.fold(0.0, f32::max) < 0.05, "and nothing clicks");
        assert_eq!(show.out[2400..], vec![[0.0; 2]; show.out.len() - 2400]);
    }

    #[test]
    fn the_ear_takes_each_sample_once_and_goes_on_round_a_loop() {
        let mut timeline = cut(vec![sound(9, 0, 30)]);
        timeline.looping = true;
        let mut tracks = Tracks::default();
        tracks
            .held
            .insert("a".into(), Held::new(Loading::ready(counted(SECOND))));
        let mut ear = Ear::default();
        // How many samples each read is analyzed from.
        let mut hear = |at: f64| {
            let before = ear.listener.analyzer.samples_seen();
            ear.hear(&timeline, Head { at, playing: true }, &tracks);
            ear.listener.analyzer.samples_seen() - before
        };
        let window = FFT_SIZE as u64;
        assert_eq!(hear(0.5), window, "a jump is one window");
        assert_eq!(hear(0.6), 4800);
        assert_eq!(hear(0.6), 0, "the same moment is nothing");
        assert_eq!(hear(0.95), window, "too far is a jump");
        // A tenth of a second round the end of a second.
        assert_eq!(hear(0.05), 4800);
        assert_eq!(hear(0.01), window, "back is a jump");
    }

    /// The last ten seconds of an hour at 29.97, a clip a second, a frame at a time: every sample
    /// comes once, and is the one its clip has there.
    #[test]
    fn an_hour_in_every_sample_is_its_own() {
        let fps = Fps::ntsc(30);
        let clips = (3590..3600).map(|k| {
            let mut clip = sound(k as u32, k * 30, 30);
            clip.from = 0.25;
            clip
        });
        let mut timeline = cut(clips.collect());
        timeline.fps = fps;
        let track = Held::new(Loading::ready(counted(2 * SECOND)));
        let tracks = Tracks {
            held: BTreeMap::from([("a".to_owned(), track)]),
            ..Tracks::default()
        };
        let mut player = Player::default();
        let mut played = Vec::new();
        let mut first = None;
        for i in 3590 * 30..=3600 * 30 {
            let at = i as f64 / fps.rate();
            let now = Now {
                elapsed: at,
                head: Head { at, playing: true },
                changed: false,
                rendering: true,
            };
            if let Some((from, sound)) = player.play(&timeline, now, &tracks) {
                let first = *first.get_or_insert(from);
                assert_eq!(from, first + played.len() as i64);
                played.extend(sound);
            }
        }
        // A frame is 1601.6 samples, so 30 are 48048, and the 107,700 before them 172,492,320.
        assert_eq!(first, Some(172_492_320));
        assert_eq!(played.len(), 480_480);
        for (i, s) in played.iter().enumerate() {
            assert_eq!(count(*s), (12_000 + i as i64 % 48_048) % 30_000, "{i}");
        }
    }
}

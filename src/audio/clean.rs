// SPDX-License-Identifier: AGPL-3.0-or-later

//! A recorded voice without what is lower than a voice, and with the room turned down between the
//! words.
//!
//! **The low cut** takes out what is under [`LOW`]: a rumble, a knock on the table, most of a
//! mains hum. It is the same however much the voice is cleaned.
//!
//! **The gate** turns down what is no louder than the room, by more the more the voice is cleaned.
//! How loud the room is and how loud the voice is said by the whole file ([`Levels`]), so nobody
//! sets a threshold. A sound with no pauses in it has nothing as quiet as a room, and is left as it
//! is. What is under the words stays under them.
//!
//! **Any stretch of it is worked out from what is near it in the file**, and from nothing that was
//! played before: the gate from the levels around, and the low cut from a run up to it. So a clip
//! is the same however it is come to, played, jumped into or rendered, and a cut in it is not
//! heard.

use super::loudness::EACH;
use super::tape::Stereo;
use super::track::{RATE, Track};
use std::f64::consts::PI;
use std::sync::{Arc, OnceLock};

/// Where the low cut is, in hertz: under a low voice.
const LOW: f64 = 80.0;

/// The two halves of a low cut that is flat over [`LOW`] and falls 24 dB an octave under it
/// (Butterworth), each by how sharp it is.
const SHARP: [f64; 2] = [0.541_196_1, 1.306_563];

/// How many samples the low cut runs up over, an eighth of a second: by then nothing is left in it
/// of where it began that a sample could hold.
const RUN_UP: usize = RATE as usize / 8;

/// The level of nothing at all, in decibels.
const NOTHING: f32 = -120.0;

/// The gate is open for this many levels after the last that was over its line, takes as many as
/// the second to shut, and opens over as many as the third before the first one.
const HOLD: i64 = 15;
const SHUTS: i64 = 20;
const OPENS: i64 = 3;

/// How far a voice cleaned as much as there is has the room turned down, in decibels.
const DEEP: f32 = 36.0;

/// How loud a file is after the low cut, a level for each hundredth of a second, in decibels.
#[derive(Debug, Clone, PartialEq)]
pub struct Levels {
    each: Vec<f32>,
    /// What a twentieth of it is quieter than, which is the room between words, and what a
    /// twentieth is louder than, which is the voice. Where it is silent altogether is neither.
    room: f32,
    voice: f32,
}

impl Levels {
    /// Measure all of `track`, which reads it: for a worker.
    pub fn of(track: &Track) -> Self {
        let mut meter = Meter::new();
        let mut each = Vec::with_capacity(track.len() / EACH + 1);
        // A second at a time.
        for at in (0..track.len()).step_by(EACH * 100) {
            let len = (track.len() - at).min(EACH * 100);
            each.extend(meter.hear(track.stretch(at as i64, len, None)));
        }
        let mut heard: Vec<f32> = each.iter().copied().filter(|l| *l > -90.0).collect();
        heard.sort_by(f32::total_cmp);
        let part = |share: usize| heard.get(heard.len() * share / 20).copied();
        Self {
            room: part(1).unwrap_or(NOTHING),
            voice: part(19).unwrap_or(NOTHING),
            each,
        }
    }

    /// The level that is a voice and not the room: just over the room, since a word may begin
    /// softly. Never near the voice's own, which a sound with no pauses is all at.
    fn line(&self) -> f32 {
        (self.room + 6.0).min(self.voice - 10.0)
    }

    /// How open the gate is over level `at`, from 0 to 1.
    fn open(&self, at: i64, line: f32) -> f32 {
        let near = at - HOLD - SHUTS..=at + OPENS;
        let loud = near.filter(|k| {
            let level = usize::try_from(*k).ok().and_then(|k| self.each.get(k));
            level.is_some_and(|level| *level >= line)
        });
        let open = loud.map(|k| {
            let (past, before) = (at - k - HOLD, k - at - 1);
            let shut = past as f32 / SHUTS as f32;
            1.0 - shut.max(before as f32 / OPENS as f32).clamp(0.0, 1.0)
        });
        open.fold(0.0, f32::max)
    }

    /// How loud the gate leaves each of `len` samples from `at`.
    fn gate(&self, amount: f32, at: i64, len: usize) -> Vec<f32> {
        let line = self.line();
        let loud = |k| 10f32.powf(-DEEP * amount * (1.0 - self.open(k, line)) / 20.0);
        let each = EACH as i64;
        // Between the middles of two levels it goes from one to the other.
        let place = |i: usize| at + i as i64 - each / 2;
        let first = place(0).div_euclid(each);
        let last = place(len).div_euclid(each);
        let louds: Vec<f32> = (first..=last + 1).map(loud).collect();
        let sample = |i| {
            let (k, into) = (place(i).div_euclid(each), place(i).rem_euclid(each));
            let k = (k - first) as usize;
            louds[k] + (louds[k + 1] - louds[k]) * into as f32 / each as f32
        };
        (0..len).map(sample).collect()
    }
}

/// `len` samples of `track` from `at`, cleaned by `amount`, 0 to 1. Until its levels are there it
/// is only cut.
pub fn read(
    track: &Track,
    levels: Option<&Levels>,
    amount: f32,
    at: i64,
    len: usize,
) -> Vec<Stereo> {
    let mut low = LowCut::new();
    let sound = track.stretch(at - RUN_UP as i64, RUN_UP + len, None);
    let mut sound: Vec<Stereo> = sound.into_iter().map(|s| low.next(s)).collect();
    sound.drain(..RUN_UP);
    if let Some(levels) = levels {
        for (s, loud) in sound.iter_mut().zip(levels.gate(amount, at, len)) {
            *s = s.map(|side| side * loud);
        }
    }
    sound
}

/// How loud a sound is after the low cut, in decibels, heard from its beginning in pieces of whole
/// levels.
pub(super) struct Meter(LowCut);

impl Meter {
    pub fn new() -> Self {
        Self(LowCut::new())
    }

    /// The level of each [`EACH`] samples of `sound`, which goes on from the last piece.
    pub fn hear(&mut self, mut sound: Vec<Stereo>) -> Vec<f32> {
        for s in &mut sound {
            *s = self.0.next(*s);
        }
        let level = |sound: &[Stereo]| {
            let sum: f32 = sound.iter().map(|[l, r]| l * l + r * r).sum();
            let mean = sum / (2 * sound.len()) as f32;
            (10.0 * mean.log10()).max(NOTHING)
        };
        sound.chunks(EACH).map(level).collect()
    }
}

/// The low cut, a sample at a time.
struct LowCut {
    /// What each half takes of a sample, and of its own last two.
    parts: [[f64; 3]; 2],
    /// What each half has kept, on either side.
    kept: [[[f64; 2]; 2]; 2],
}

impl LowCut {
    fn new() -> Self {
        let turn = 2.0 * PI * LOW / f64::from(RATE);
        // Bristow-Johnson's high pass.
        let parts = SHARP.map(|sharp| {
            let bend = turn.sin() / (2.0 * sharp);
            let part = |part: f64| part / (1.0 + bend);
            [
                f64::midpoint(1.0, turn.cos()),
                -2.0 * turn.cos(),
                1.0 - bend,
            ]
            .map(part)
        });
        Self {
            parts,
            kept: Default::default(),
        }
    }

    fn next(&mut self, sample: Stereo) -> Stereo {
        std::array::from_fn(|side| {
            let halves = self.parts.iter().zip(&mut self.kept);
            let cut = halves.fold(f64::from(sample[side]), |x, ([take, back, far], kept)| {
                let [near, old] = kept[side];
                let y = take * x + near;
                kept[side] = [old - 2.0 * take * x - back * y, take * x - far * y];
                y
            });
            cut as f32
        })
    }
}

/// A file's levels, measured on a thread of its own.
#[derive(Debug, Clone)]
pub struct Measured(Arc<OnceLock<Levels>>);

impl Measured {
    /// Start measuring. Never waits.
    pub fn start(track: Arc<Track>) -> Self {
        let slot = Arc::new(OnceLock::new());
        let landing = Arc::clone(&slot);
        std::thread::spawn(move || landing.set(Levels::of(&track)));
        Self(slot)
    }

    /// What they are, once they are measured.
    pub fn levels(&self) -> Option<&Levels> {
        self.0.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = RATE as usize;

    fn tone(hertz: f64, loud: f64) -> impl Fn(usize) -> f32 {
        move |n| ((2.0 * PI * hertz * n as f64 / f64::from(RATE)).sin() * loud) as f32
    }

    fn track(len: usize, sample: impl Fn(usize) -> f32) -> Track {
        Track::from_samples((0..len).map(sample).collect())
    }

    fn loudest(sound: &[Stereo]) -> f32 {
        sound.iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    }

    /// Four seconds of a room, a tone a hundredth as loud as full, with a word of half a second in
    /// each: a tone at a quarter, from half a second in.
    fn words() -> Track {
        let (room, word) = (tone(1000.0, 0.01), tone(300.0, 0.25));
        track(4 * SECOND, move |n| {
            let said = (SECOND / 2..SECOND).contains(&(n % SECOND));
            room(n) + if said { word(n) } else { 0.0 }
        })
    }

    /// An octave under it is a sixteenth, 24 dB, and as much again for each. At it is the root of
    /// a half, and what a voice has is left as it is.
    #[test]
    fn what_is_lower_than_a_voice_is_cut() {
        for (hertz, left) in [
            (20.0, 1.0 / 256.0),
            (40.0, 0.0624),
            (80.0, std::f32::consts::FRAC_1_SQRT_2),
            (400.0, 1.0),
        ] {
            let track = track(SECOND, tone(hertz, 0.5));
            let sound = read(&track, None, 1.0, SECOND as i64 / 2, SECOND / 2);
            let is = loudest(&sound) / 0.5;
            assert!(
                (is / left - 1.0).abs() < 0.01,
                "{hertz} Hz: {is} for {left}"
            );
        }
    }

    /// The room is at -43 dB, a hundredth over the root of two, and a word at -15. Half cleaned
    /// the room is turned down by 18, to 0.126 of what it is.
    #[test]
    fn the_room_is_turned_down_between_the_words() {
        let track = words();
        let levels = Levels::of(&track);
        assert!((levels.room + 43.0).abs() < 0.1, "{}", levels.room);
        assert!((levels.voice + 15.0).abs() < 0.1, "{}", levels.voice);
        assert_eq!(levels.each.len(), 400);
        let is = |amount, at: f64, len: f64| {
            let [at, len] = [at, len].map(|s| s * f64::from(RATE));
            let clean = read(&track, Some(&levels), amount, at as i64, len as usize);
            let cut = read(&track, None, amount, at as i64, len as usize);
            loudest(&clean) / loudest(&cut)
        };
        for (amount, left) in [(0.0, 1.0), (0.5, 0.125_89), (1.0, 0.015_85)] {
            // The words are whole from their first sample to their last, and the room is down from
            // 35 hundredths after one to 4 before the next.
            assert!((is(amount, 1.5, 0.5) - 1.0).abs() < 1e-6, "{amount}");
            assert!((is(amount, 1.5, 0.005) - 1.0).abs() < 1e-6, "{amount}");
            let room = is(amount, 2.36, 0.09);
            assert!((room / left - 1.0).abs() < 0.001, "{amount}: {room}");
        }
        // It goes down and comes up by no more than a sample can hide.
        let gate = levels.gate(1.0, 0, 4 * SECOND);
        let steepest = gate.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(steepest.fold(0.0, f32::max) < 0.002);
    }

    /// A tenth of a second at a sixth of the word it leads into, 12 dB over the room: no more of it
    /// is lost the more the voice is cleaned.
    #[test]
    fn a_word_that_begins_softly_is_whole() {
        let (room, word) = (tone(1000.0, 0.01), tone(300.0, 1.0));
        let track = track(2 * SECOND, move |n| {
            let loud = match n * 10 / SECOND {
                0..=9 => 0.0,
                10 => 0.04,
                _ => 0.25,
            };
            room(n) + word(n) * loud
        });
        let levels = Levels::of(&track);
        let gate = levels.gate(1.0, SECOND as i64, SECOND);
        assert!(gate.iter().all(|loud| *loud == 1.0));
        assert!(levels.gate(1.0, 0, SECOND / 2).iter().all(|g| *g < 0.016));
    }

    /// Music, a noise and silence have no room between words.
    #[test]
    fn a_sound_with_no_pauses_is_left_as_it_is() {
        let sway = |n: usize| tone(220.0, 0.2)(n) * (1.0 + 0.5 * tone(3.0, 1.0)(n));
        for track in [
            track(3 * SECOND, sway),
            track(3 * SECOND, tone(500.0, 0.001)),
            track(3 * SECOND, |_| 0.0),
        ] {
            let levels = Levels::of(&track);
            let gate = levels.gate(1.0, 0, 2 * SECOND);
            assert!(gate.iter().all(|loud| *loud == 1.0), "{:?}", levels.voice);
        }
        assert!(Levels::of(&track(0, |_| 0.0)).each.is_empty());
    }

    /// Whatever is asked for at once, and out past either end.
    #[test]
    fn it_is_the_same_wherever_it_is_come_to() {
        let track = words();
        let levels = Levels::of(&track);
        let clean = |at, len| read(&track, Some(&levels), 0.7, at, len);
        let whole = clean(-1000, 4 * SECOND + 2000);
        for (at, len) in [
            (-1000, 700),
            (-300, 800),
            (50_001, 801),
            (23_999, 1),
            (191_500, 900),
        ] {
            let from = (at + 1000) as usize;
            for (i, (a, b)) in clean(at, len).iter().zip(&whole[from..]).enumerate() {
                assert!((a[0] - b[0]).abs() < 1e-7, "{i} from {at}: {a:?}, {b:?}");
            }
        }
        assert!(clean(0, 0).is_empty());
    }
}

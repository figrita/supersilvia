// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a whole sound file is: its tempo, its beats and bars, its key and chords, and the stretches of it
//! that loop.
//!
//! [`Heard`] is measured once and takes the time. A [`Song`] is read from it, and read again at once where
//! a person says that the tempo is half of that or that the bar begins a beat later ([`Asked`]), since no
//! machine is always right about either. See docs/media.md.

pub mod bars;
mod beats;
pub mod harmony;
pub mod hear;
pub mod loops;

use super::track::{RATE, Track};
pub use harmony::Root;
use hear::Heard;
use std::path::Path;

/// How the tempo is counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tempo {
    /// As it was heard.
    #[default]
    Heard,
    Half,
    Double,
}

/// What a person knows better.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Asked {
    pub tempo: Tempo,
    /// Beats to a bar, where it is not for the sound to say.
    pub meter: Option<usize>,
    /// How many beats later each bar begins.
    pub one: usize,
}

/// One bar: the beat it begins on, and the chords in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub beat: usize,
    /// One, or that of each half where they are two. Empty where none is heard.
    pub chords: Vec<Root>,
}

/// A stretch that goes round.
#[derive(Debug, Clone, PartialEq)]
pub struct Loop {
    /// Its first bar, from 0, and how many there are.
    pub bar: usize,
    pub bars: usize,
    /// Where to cut it, in samples.
    pub from: usize,
    pub to: usize,
    /// How well it goes round, 0 to 1.
    pub fits: f32,
}

impl Loop {
    /// Seconds to one bar of it.
    pub fn bar_seconds(&self) -> f64 {
        (self.to - self.from) as f64 / f64::from(RATE) / self.bars as f64
    }
}

#[derive(Debug, Clone, Default)]
pub struct Song {
    /// How long it is, in seconds.
    pub seconds: f64,
    /// Where each beat is, in seconds, and its place in its bar from 0.
    pub beats: Vec<(f64, usize)>,
    /// Beats to a bar.
    pub meter: usize,
    /// Whole ones only.
    pub bars: Vec<Bar>,
    pub key: Option<Root>,
    /// How far from 440 Hz its A is, in cents.
    pub tuning: f32,
    /// It is whole bars from its first sample to its last: a loop already.
    pub is_loop: bool,
    likes: Vec<bars::Like>,
}

/// The longest file that may be a loop already, in seconds.
const SHORT: f64 = 40.0;

/// The loops that are looked for, in bars.
pub const LENGTHS: [usize; 4] = [1, 2, 4, 8];

impl Song {
    pub fn of(heard: &Heard, asked: Asked) -> Self {
        let mut at = beats::find(heard, asked.tempo);
        let seconds = heard.len as f64 / f64::from(RATE);
        // Where the next would be, which a bar may end at.
        if let [.., before, last] = at[..] {
            let next = 2.0 * last - before;
            if next < seconds + 0.06 {
                at.push(next.min(seconds));
            }
        }
        let mut likes = bars::likes(heard, &at);
        let meter = asked.meter.unwrap_or_else(|| bars::meter(&likes));
        let is_loop = is_whole(&mut at, seconds, meter);
        if is_loop {
            likes = bars::likes(heard, &at);
        }
        let places = if is_loop {
            (0..at.len()).map(|i| i % meter).collect()
        } else {
            bars::places(&likes, meter)
        };
        let later = asked.one % meter;
        let places: Vec<usize> = places.iter().map(|p| (p + meter - later) % meter).collect();
        // The one after the last beat is where that ends and is no beat.
        if at.last().is_some_and(|last| *last >= seconds - 0.06) {
            likes.pop();
        }
        let key = harmony::key(heard).map(|(key, _)| key);
        let starts: Vec<usize> = (0..at.len()).filter(|i| places[*i] == 0).collect();
        let bars: Vec<usize> = (starts.windows(2))
            .filter(|w| w[1] - w[0] == meter)
            .map(|w| w[0])
            .collect();
        // A chord for each half of a bar, which may be one.
        let halves = bars.iter().flat_map(|beat| {
            let bar = likes.get(*beat..beat + meter).unwrap_or_default();
            let (a, b) = bar.split_at(bar.len() / 2);
            [(a, true), (b, false)]
        });
        let chords = harmony::chords(&halves.collect::<Vec<_>>(), key);
        let bars = (bars.into_iter().zip(chords.chunks(2)))
            .map(|(beat, halves)| {
                let mut chords: Vec<Root> = halves.iter().flatten().copied().collect();
                chords.dedup();
                Bar { beat, chords }
            })
            .collect();
        Self {
            seconds,
            beats: at.into_iter().zip(places).collect(),
            meter,
            bars,
            key,
            tuning: heard.notes.tuning * 100.0,
            is_loop,
            likes,
        }
    }

    /// Beats a minute, by the one in the middle. `None` where there is no beat.
    pub fn tempo(&self) -> Option<f64> {
        let mut gaps: Vec<f64> = self.beats.windows(2).map(|w| w[1].0 - w[0].0).collect();
        gaps.sort_by(f64::total_cmp);
        gaps.get(gaps.len() / 2).map(|gap| 60.0 / gap)
    }

    /// Each chord, from when to when, in seconds: one that is played on is one.
    pub fn chords(&self) -> Vec<(f64, f64, Root)> {
        let at = |beat: usize| self.beats.get(beat).map_or(self.seconds, |beat| beat.0);
        let mut found: Vec<(f64, f64, Root)> = Vec::new();
        for bar in &self.bars {
            let each = self.meter / bar.chords.len().max(1);
            for (i, chord) in bar.chords.iter().enumerate() {
                let is_last = i + 1 == bar.chords.len();
                let end = if is_last { self.meter } else { (i + 1) * each };
                let (from, to) = (at(bar.beat + i * each), at(bar.beat + end));
                match found.last_mut() {
                    Some((_, end, was)) if was == chord && from - *end < 0.01 => *end = to,
                    _ => found.push((from, to, *chord)),
                }
            }
        }
        found
    }

    /// The loops of `bars` bars, the best first.
    pub fn loops(&self, heard: &Heard, sound: &[f32], bars: usize) -> Vec<Loop> {
        let at: Vec<f64> = self.beats.iter().map(|b| b.0).collect();
        let mut out = Vec::new();
        // Bars that follow one another: one with a beat too many is in no loop.
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for bar in &self.bars {
            match runs.last_mut() {
                Some(run) if run.last() == Some(&bar.beat) => run.push(bar.beat + self.meter),
                _ => runs.push(vec![bar.beat, bar.beat + self.meter]),
            }
        }
        let beats = loops::Beats {
            likes: &self.likes,
            at: &at,
            is_loop: self.is_loop,
        };
        let found = loops::find(beats, &runs, bars);
        for it in found {
            let Some(bar) = self.bars.iter().position(|b| b.beat == it.from) else {
                continue;
            };
            let (mut from, mut to) = loops::cut(heard, sound, at[it.from], at[it.to]);
            // A loop is cut already, at both of its own ends.
            if self.is_loop && it.from == 0 {
                from = 0;
            }
            if self.is_loop && it.to + 1 == at.len() {
                to = sound.len();
            }
            out.push(Loop {
                bar,
                bars,
                from,
                to,
                fits: it.fits,
            });
        }
        out
    }
}

/// As a file of so many bars is named: `4 bars`.
pub fn named(bars: usize) -> String {
    if bars == 1 {
        "1 bar".to_owned()
    } else {
        format!("{bars} bars")
    }
}

/// Write one loop of `source` as a WAV file at `to`, both sides.
///
/// # Errors
/// The source could not be read, or the file written.
pub fn save(source: &Path, cache: &Path, it: &Loop, to: &Path) -> Result<(), String> {
    let sound = Track::decode(source, cache)?.both(it.from, it.to)?;
    super::taking::write_both(to, &sound).map_err(|e| format!("{}: {e}", to.display()))
}

/// Whether a short file is whole bars from end to end, and then its beats are those that divide it.
fn is_whole(beats: &mut Vec<f64>, seconds: f64, meter: usize) -> bool {
    let (Some(first), n) = (beats.first().copied(), beats.len()) else {
        return false;
    };
    if seconds > SHORT || n < 4 {
        return false;
    }
    let mut gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let period = gaps[gaps.len() / 2];
    let whole = (seconds / period).round();
    let (off, count) = ((seconds / period - whole).abs(), whole as usize);
    // The first is at its start, or it is the one before that was missed.
    let from_start = (first / period).fract();
    let starts = from_start.min(1.0 - from_start) < 0.15;
    if count < meter || !count.is_multiple_of(meter) || off > 0.15 || !starts {
        return false;
    }
    // A band is not as even as that: each is the one that was found, where one was.
    let even = (0..=count).map(|i| i as f64 * seconds / whole);
    let found = even.map(|at| {
        let near = (beats.iter().copied()).min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
        near.filter(|near| (near - at).abs() < 0.15 * period)
            .unwrap_or(at)
    });
    let mut found: Vec<f64> = found.collect();
    (found[0], found[count]) = (0.0, seconds);
    *beats = found;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    use std::sync::OnceLock;

    /// Am G F E, a bar of each, with a bass drum on one and three and a snare on two and four.
    const CHORDS: [(&str, [f32; 4]); 4] = [
        ("Am", [110.0, 220.0, 261.63, 329.63]),
        ("G", [98.0, 196.0, 246.94, 293.66]),
        ("F", [87.31, 174.61, 220.0, 261.63]),
        ("E", [82.41, 207.65, 246.94, 329.63]),
    ];

    /// So many bars of it at `bpm`, `late` seconds of silence first.
    fn band(bpm: f64, bars: usize, late: f64) -> Vec<f32> {
        let rate = f64::from(RATE);
        let beat = 60.0 / bpm;
        let len = ((late + beat * 4.0 * bars as f64) * rate).round() as usize;
        let mut random = 7_u32;
        (0..len)
            .map(|i| {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (random >> 8) as f32 / 8_388_608.0 - 1.0;
                let t = i as f64 / rate - late;
                if t < 0.0 {
                    return 0.0;
                }
                let n = (t / beat) as usize;
                let on = (t - n as f64 * beat) as f32;
                let notes = CHORDS[n / 4 % 4].1;
                let chord: f32 = notes
                    .iter()
                    .map(|hz| (TAU * (hz * t as f32).fract()).sin())
                    .sum();
                let drum = if n.is_multiple_of(2) {
                    (TAU * (50.0 * on + 3.0 * (1.0 - (-35.0 * on).exp()))).sin() * (-9.0 * on).exp()
                } else {
                    0.5 * noise * (-18.0 * on).exp()
                };
                let hat = (t / (beat * 0.5)).fract() as f32;
                0.06 * chord + 0.6 * drum + 0.08 * noise * (-25.0 * hat).exp()
            })
            .collect()
    }

    /// Twenty bars at 96 with a third of a second before them, listened to once for all the tests.
    fn song() -> &'static (Vec<f32>, Heard) {
        static ONE: OnceLock<(Vec<f32>, Heard)> = OnceLock::new();
        ONE.get_or_init(|| {
            let sound = band(96.0, 20, LATE);
            let heard = Heard::of(&sound);
            (sound, heard)
        })
    }
    const LATE: f64 = 0.33;
    const BEAT: f64 = 60.0 / 96.0;

    #[test]
    fn its_tempo_bars_key_and_chords_are_heard() {
        let song = Song::of(&song().1, Asked::default());
        let tempo = song.tempo().unwrap();
        assert!((tempo - 96.0).abs() < 0.3, "{tempo}");
        assert_eq!(song.meter, 4);
        assert!(song.beats.len() >= 78, "{}", song.beats.len());
        for (at, place) in &song.beats {
            let n = (at - LATE) / BEAT;
            assert!((n - n.round()).abs() * BEAT < 0.02, "{at}");
            assert_eq!(n.round() as usize % 4, *place, "{at}");
        }
        assert_eq!(song.key.unwrap().key(), "A minor");
        assert!(song.tuning.abs() < 4.0, "{}", song.tuning);
        assert!(song.bars.len() >= 18);
        for bar in &song.bars {
            let nth = ((song.beats[bar.beat].0 - LATE) / BEAT / 4.0).round() as usize;
            let said: Vec<String> = bar.chords.iter().map(|c| c.chord()).collect();
            assert_eq!(said, [CHORDS[nth % 4].0], "bar {nth}");
        }
    }

    /// Every note of these is in a triad that is another chord, and the bass and the seventh say which it is. Drums
    /// alone are no chord.
    #[test]
    fn a_seventh_is_heard_by_its_root() {
        let rate = RATE as f32;
        let play = |chords: [[u8; 5]; 4], level: f32| -> Vec<f32> {
            let mut random = 7_u32;
            let sample = |i: usize| {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (random >> 8) as f32 / 8_388_608.0 - 1.0;
                let t = i as f32 / rate;
                let (beat, on) = ((t * 2.0) as usize, t % 0.5);
                let ring = |key: u8| {
                    let hz = 440.0 * 2.0_f32.powf((f32::from(key) - 69.0) / 12.0);
                    let parts = (1..5_u8).map(f32::from);
                    parts
                        .map(|n| (TAU * (hz * n * t).fract()).sin() / n)
                        .sum::<f32>()
                };
                let notes: f32 = chords[beat / 4 % 4].into_iter().map(ring).sum();
                0.05 * level * notes + 0.3 * noise * (-25.0 * on).exp()
            };
            (0..RATE as usize * 48).map(sample).collect()
        };
        // Fm7, A#m7, Cm7 and C#maj7.
        let sevenths = [
            [29, 56, 60, 63, 65],
            [34, 56, 58, 61, 65],
            [36, 55, 58, 60, 63],
            [37, 56, 60, 61, 65],
        ];
        let song = |sound: &[f32]| Song::of(&Heard::of(sound), Asked::default());
        let found = song(&play(sevenths, 1.0)).chords();
        assert!(found.len() >= 20, "{}", found.len());
        for (from, to, chord) in found {
            let bar = (f64::midpoint(from, to) / 2.0) as usize;
            let is = ["Fm", "A#m", "Cm", "C#"][bar % 4];
            assert_eq!(chord.chord(), is, "{from}");
        }
        assert!(song(&play(sevenths, 0.0)).chords().is_empty());
    }

    #[test]
    fn a_loop_is_as_long_as_its_bars() {
        let (sound, heard) = song();
        let song = Song::of(heard, Asked::default());
        for bars in LENGTHS {
            let loops = song.loops(heard, sound, bars);
            assert!(!loops.is_empty(), "{bars}");
            for it in &loops {
                let off = it.bar_seconds() * bars as f64 - BEAT * 4.0 * bars as f64;
                assert!(off.abs() < 0.0015, "{bars}: {off}");
                let n = (it.from as f64 / f64::from(RATE) - LATE) / BEAT / 4.0;
                assert!((n - n.round()).abs() * BEAT * 4.0 < 0.01, "{bars}: {n}");
            }
        }
        // Four bars come round and one doesn't: the next is another chord.
        let best = |bars| song.loops(heard, sound, bars)[0].fits;
        assert!(
            best(4) > 0.9 && best(4) > best(1) + 0.03,
            "{} {}",
            best(4),
            best(1)
        );
    }

    #[test]
    fn a_person_knows_better() {
        let heard = &song().1;
        let as_heard = Song::of(heard, Asked::default());
        let asked = |asked| Song::of(heard, asked);
        let half = asked(Asked {
            tempo: Tempo::Half,
            ..Asked::default()
        });
        assert!((half.tempo().unwrap() - 48.0).abs() < 0.5);
        let double = asked(Asked {
            tempo: Tempo::Double,
            ..Asked::default()
        });
        assert!((double.tempo().unwrap() - 192.0).abs() < 2.0);
        let later = asked(Asked {
            one: 1,
            ..Asked::default()
        });
        assert_eq!(later.beats.len(), as_heard.beats.len());
        for (a, b) in later.beats.iter().zip(&as_heard.beats) {
            assert_eq!((a.0, (a.1 + 1) % 4), *b);
        }
        let threes = asked(Asked {
            meter: Some(3),
            ..Asked::default()
        });
        assert!(threes.beats.iter().all(|b| b.1 < 3) && threes.meter == 3);
    }

    /// A file of four bars is a loop from its first sample to its last.
    #[test]
    fn a_loop_is_known_for_one() {
        let sound = band(90.0, 4, 0.0);
        let heard = Heard::of(&sound);
        let song = Song::of(&heard, Asked::default());
        assert!(song.is_loop);
        let whole = &song.loops(&heard, &sound, 4)[0];
        assert_eq!((whole.from, whole.to), (0, sound.len()));
        assert!(whole.fits > 0.9, "{}", whole.fits);
        // And one that ends in the middle of a bar isn't.
        let short = &sound[..sound.len() * 29 / 32];
        assert!(!Song::of(&Heard::of(short), Asked::default()).is_loop);
    }

    #[test]
    fn what_has_no_beat_has_no_loops() {
        let mut random = 9_u32;
        let hiss = (0..480_000).map(|_| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            0.2 * ((random >> 8) as f32 / 8_388_608.0 - 1.0)
        });
        for sound in [vec![], vec![0.0; 100], vec![0.0; 480_000], hiss.collect()] {
            let heard = Heard::of(&sound);
            let song = Song::of(&heard, Asked::default());
            for bars in LENGTHS {
                assert!(song.loops(&heard, &sound, bars).is_empty());
            }
        }
    }

    /// Both sides of a loop are in the file it is saved as, to the sample.
    #[test]
    fn a_saved_loop_is_the_sound_between_its_ends() {
        let folder =
            std::env::temp_dir().join(format!("supersilvia-saved-loop-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let both: Vec<[f32; 2]> = (0..48_000)
            .map(|i| [i as f32 / 1e5, -(i as f32) / 1e5])
            .collect();
        let (from, to) = (folder.join("from.wav"), folder.join("to.wav"));
        crate::audio::taking::write_both(&from, &both).unwrap();
        let it = Loop {
            bar: 0,
            bars: 1,
            from: 1000,
            to: 31_000,
            fits: 1.0,
        };
        save(&from, &folder, &it, &to).unwrap();
        let bytes = std::fs::read(&to).unwrap();
        let said: Vec<f32> = (bytes[44..].as_chunks().0.iter())
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        // What is decoded is kept in 16 bits.
        let want = both[1000..31_000].as_flattened();
        assert_eq!(said.len(), want.len());
        assert!(said.iter().zip(want).all(|(a, b)| (a - b).abs() < 2e-4));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

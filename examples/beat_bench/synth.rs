// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tracks made by rule, so that where their beats are is known exactly.
//!
//! Drums, a bass and a chord, all of them plain. They find a clock that is broken; that one does
//! well on them says little about music.

use crate::marks::{Mark, Marks};
use std::f64::consts::TAU;

pub const RATE: u32 = 48_000;

/// A bar in sixteenths: `x` is a hit and `o` a soft one.
#[derive(Clone, Copy)]
struct Groove {
    kick: &'static str,
    snare: &'static str,
    hat: &'static str,
    /// How late every second eighth is, in beats.
    swing: f64,
}

const FOUR: Groove = Groove {
    kick: "x...x...x...x...",
    snare: "....x.......x...",
    hat: "..x...x...x...x.",
    swing: 0.0,
};
const BREAK: Groove = Groove {
    kick: "x.x.......xx....",
    snare: "....x..o.o..x..o",
    hat: "x.x.x.x.x.x.x.x.",
    swing: 0.0,
};
const TWO_STEP: Groove = Groove {
    kick: "x.........x.....",
    snare: "....x.......x...",
    hat: "x.x.x.x.x.x.x.x.",
    swing: 0.0,
};
const HALF_TIME: Groove = Groove {
    kick: "x.....x.........",
    snare: "........x.......",
    hat: "x..ox..ox..ox.o.",
    swing: 0.0,
};
const SWING: Groove = Groove {
    kick: "x.....x.x.......",
    snare: "....x.......x...",
    hat: "x.x.x.x.x.x.x.x.",
    swing: 1.0 / 6.0,
};
#[cfg(test)]
const KICKS: Groove = Groove {
    kick: "x...x...x...x...",
    snare: "",
    hat: "",
    swing: 0.0,
};

/// Bars at one tempo.
#[derive(Clone, Copy)]
struct Section {
    bpm: f64,
    bars: u32,
    /// `None` for a breakdown: the chord alone.
    groove: Option<Groove>,
    /// Silence before it, in seconds.
    gap: f64,
}

fn at(bpm: f64, bars: u32, groove: Groove) -> Section {
    Section {
        bpm,
        bars,
        groove: Some(groove),
        gap: 0.0,
    }
}

fn breakdown(bpm: f64, bars: u32) -> Section {
    Section {
        bpm,
        bars,
        groove: None,
        gap: 0.0,
    }
}

/// Every track: its name, its sound and its marks.
pub fn tracks() -> Vec<(&'static str, Vec<f32>, Marks)> {
    let back_late = Section {
        gap: 0.2,
        ..at(128.0, 24, FOUR)
    };
    let mut tracks: Vec<_> = [
        ("four-090", vec![at(90.0, 30, FOUR)]),
        ("four-126", vec![at(126.0, 40, FOUR)]),
        ("four-140", vec![at(140.0, 45, FOUR)]),
        ("breakbeat-135", vec![at(135.0, 44, BREAK)]),
        ("breakbeat-165", vec![at(165.0, 54, BREAK)]),
        ("two-step-174", vec![at(174.0, 58, TWO_STEP)]),
        ("half-time-140", vec![at(140.0, 45, HALF_TIME)]),
        ("swing-100", vec![at(100.0, 34, SWING)]),
        (
            "breakdown-128",
            vec![
                at(128.0, 24, FOUR),
                breakdown(128.0, 12),
                at(128.0, 24, FOUR),
            ],
        ),
        // The beat comes back a fifth of a second, 0.43 of a beat, off where it would have been.
        (
            "breakdown-late-128",
            vec![at(128.0, 24, FOUR), breakdown(128.0, 12), back_late],
        ),
        (
            "step-126-130",
            vec![at(126.0, 28, FOUR), at(130.0, 28, FOUR)],
        ),
    ]
    .into_iter()
    .map(|(name, sections)| {
        let (sound, marks) = play(&sections);
        (name, finish(&sound), marks)
    })
    .collect();
    let (sound, marks) = mix();
    tracks.push(("mix-124-134", finish(&sound), marks));
    let none = || Marks::default();
    tracks.push(("silence", vec![0.0; 30 * RATE as usize], none()));
    let mut noise = Noise(9);
    let hiss = (0..30 * RATE).map(|_| 0.2 * noise.next() as f32).collect();
    tracks.push(("noise", hiss, none()));
    tracks
}

/// A kick on every beat and nothing else.
#[cfg(test)]
pub fn kicks(bpm: f64, seconds: f64) -> (Vec<f32>, Marks) {
    let bars = (seconds * bpm / 240.0).ceil() as u32;
    let (sound, marks) = play(&[at(bpm, bars, KICKS)]);
    (finish(&sound), marks)
}

/// One track faded into another at another tempo, over sixteen seconds in the middle. The fade
/// is a break in the marks: no one beat is right in it.
fn mix() -> (Vec<f64>, Marks) {
    const FROM: f64 = 40.0;
    const TO: f64 = 56.0;
    let (out, out_marks) = play(&[at(124.0, 30, FOUR)]);
    let (into, into_marks) = play(&[at(134.0, 38, BREAK)]);
    let late = (FROM * f64::from(RATE)) as usize;
    let mut sound = vec![0.0; late + into.len()];
    for (i, sound) in sound.iter_mut().enumerate() {
        let t = i as f64 / f64::from(RATE);
        let fade = ((t - FROM) / (TO - FROM)).clamp(0.0, 1.0);
        let out = out.get(i).copied().unwrap_or(0.0);
        let into = i.checked_sub(late).map_or(0.0, |i| into[i]);
        *sound = out * (1.0 - fade).sqrt() + into * fade.sqrt();
    }
    let mut beats: Vec<Mark> = out_marks.beats;
    beats.retain(|m| m.at < FROM);
    beats.extend((into_marks.beats.iter()).filter_map(|m| {
        let at = m.at + FROM;
        (at >= TO).then_some(Mark { at, ..*m })
    }));
    let marks = Marks {
        beats,
        breaks: vec![(FROM, TO)],
    };
    (sound, marks)
}

fn play(sections: &[Section]) -> (Vec<f64>, Marks) {
    let mut marks = Marks::default();
    let mut sound = Vec::new();
    let mut from = 0.5;
    let mut noise = Noise(1);
    for section in sections {
        from += section.gap;
        let beat = 60.0 / section.bpm;
        let to = from + f64::from(section.bars) * 4.0 * beat;
        sound.resize((to * f64::from(RATE)) as usize, 0.0);
        if section.groove.is_none() {
            marks.breaks.push((from, to));
        } else if let Some(last) = marks.breaks.last_mut()
            && last.1 < from
        {
            last.1 = from;
        }
        for bar in 0..section.bars {
            let at = from + f64::from(bar) * 4.0 * beat;
            let root = [55.0, 43.65, 65.41, 49.0][bar as usize % 4];
            chord(&mut sound, at, 4.0 * beat, root);
            let Some(groove) = section.groove else {
                continue;
            };
            for n in 0..4 {
                marks.beats.push(Mark {
                    at: at + f64::from(n) * beat,
                    downbeat: n == 0,
                });
            }
            for step in 0..16_u32 {
                let late = if step % 4 == 2 { groove.swing } else { 0.0 };
                let at = at + (f64::from(step) / 4.0 + late) * beat;
                let hit = |row: &str| match row.as_bytes().get(step as usize) {
                    Some(b'x') => 1.0,
                    Some(b'o') => 0.35,
                    _ => 0.0,
                };
                kick(&mut sound, at, hit(groove.kick));
                snare(&mut sound, at, hit(groove.snare), &mut noise);
                hat(&mut sound, at, hit(groove.hat), &mut noise);
                if step % 2 == 0 && step % 4 != 0 && !groove.hat.is_empty() {
                    bass(&mut sound, at, root, beat / 2.0);
                }
            }
        }
        from = to;
    }
    (sound, marks)
}

/// Adds `voice`, of the seconds since `at`, for `seconds`.
fn add(sound: &mut [f64], at: f64, seconds: f64, mut voice: impl FnMut(f64) -> f64) {
    let rate = f64::from(RATE);
    let first = (at * rate).ceil() as usize;
    let len = (seconds * rate) as usize;
    for (i, sound) in sound.iter_mut().enumerate().skip(first).take(len) {
        *sound += voice(i as f64 / rate - at);
    }
}

fn kick(sound: &mut [f64], at: f64, level: f64) {
    if level > 0.0 {
        // A sine falling from 160 Hz to 50.
        add(sound, at, 0.3, |t| {
            let turns = 50.0 * t + 110.0 / 35.0 * (1.0 - (-35.0 * t).exp());
            level * (TAU * turns).sin() * (-9.0 * t).exp()
        });
    }
}

fn snare(sound: &mut [f64], at: f64, level: f64, noise: &mut Noise) {
    if level > 0.0 {
        add(sound, at, 0.2, |t| {
            let body = (TAU * 190.0 * t).sin() * (-30.0 * t).exp();
            0.5 * level * (noise.next() * (-18.0 * t).exp() + body)
        });
    }
}

fn hat(sound: &mut [f64], at: f64, level: f64, noise: &mut Noise) {
    if level > 0.0 {
        let mut before = 0.0;
        add(sound, at, 0.08, |t| {
            let new = noise.next();
            // What changes from sample to sample is the top of the noise.
            let top = new - before;
            before = new;
            0.2 * level * top * (-60.0 * t).exp()
        });
    }
}

fn bass(sound: &mut [f64], at: f64, root: f64, seconds: f64) {
    add(sound, at, seconds, |t| {
        let wave = (1..=4).map(|n| (TAU * root * f64::from(n) * t).sin() / f64::from(n));
        0.2 * wave.sum::<f64>() * (-6.0 * t).exp()
    });
}

fn chord(sound: &mut [f64], at: f64, seconds: f64, root: f64) {
    add(sound, at, seconds, |t| {
        let edge = (t / 0.05).min((seconds - t) / 0.05).clamp(0.0, 1.0);
        let notes = [4.0, 6.0, 8.0, 9.5].map(|n| (TAU * root * n * t).sin());
        0.04 * edge * notes.iter().sum::<f64>()
    });
}

fn finish(sound: &[f64]) -> Vec<f32> {
    let peak = sound.iter().fold(1e-9_f64, |peak, s| peak.max(s.abs()));
    sound.iter().map(|s| (s / peak * 0.9) as f32).collect()
}

/// White noise, -1 to 1, the same every time.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0 >> 8) / 8_388_608.0 - 1.0
    }
}

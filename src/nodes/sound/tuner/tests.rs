// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ear against strings and tones whose pitch is known.

use super::*;
use std::f64::consts::{PI, TAU};

const SET: Set = Set {
    reference: 440.0,
    gate: -45.0,
};

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0 >> 8) / f64::from(1 << 23) - 1.0
    }
}

/// What it said, and when in seconds: the key of each note, and `None` where one ended.
fn hear(sound: impl Iterator<Item = f64>) -> Vec<(f64, Option<(i32, Why)>)> {
    let mut ear = Ear::default();
    let mut all = Vec::new();
    for (i, x) in sound.enumerate() {
        let said = ear.hears(x as f32, &SET).map(|said| match said {
            Said::On(why, _) => Some((ear.reading().unwrap().key, why)),
            Said::Off => None,
        });
        all.extend(said.map(|said| ((i + 1) as f64 / SECOND, said)));
    }
    all
}

/// The notes alone.
fn keys(said: &[(f64, Option<(i32, Why)>)]) -> Vec<i32> {
    let notes = said.iter().filter_map(|(_, said)| *said);
    notes.map(|(key, _)| key).collect()
}

fn steady(seconds: f64, of: impl Fn(f64) -> f64) -> impl Iterator<Item = f64> {
    (0..(seconds * SECOND) as usize).map(move |i| of(i as f64 / SECOND))
}

/// A sine, a saw, and a saw that has next to nothing of its own note in it.
fn tone(shape: usize, hertz: f64, t: f64) -> f64 {
    let many = [1, 30, 30][shape].min((20_000.0 / hertz) as usize);
    let overtone = |k: usize| {
        let loud = if shape == 2 && k == 1 { 0.15 } else { 1.0 };
        loud * (TAU * k as f64 * hertz * t).sin() / k as f64
    };
    0.3 * (1..=many).map(overtone).sum::<f64>()
}

/// How far off it is at the most, in cents, from half a second on.
fn worst(hertz: f64, sound: impl Iterator<Item = f64>) -> f64 {
    let mut ear = Ear::default();
    let mut worst = 0.0f64;
    for (i, x) in sound.enumerate() {
        ear.hears(x as f32, &SET);
        if i > 24_000 && i.is_multiple_of(LOOK) {
            let pitch = ear.reading().map_or(1.0, |reading| reading.pitch);
            worst = worst.max((1200.0 * (pitch / hertz).log2()).abs());
        }
    }
    worst
}

/// Within a fifth of a cent from the low B of a bass to over 2 kHz, whatever the overtones, and within one
/// with a hiss 23 dB under it, but for a low sine, which a hiss covers more of.
#[test]
fn it_is_right_to_a_cent() {
    for hertz in [30.87, 41.2, 82.41, 110.9, 196.0, 440.0, 1046.5, 2093.0] {
        for shape in 0..3 {
            let off = worst(hertz, steady(1.0, |t| tone(shape, hertz, t)));
            assert!(off < 0.2, "{shape} {hertz}: {off}");
            let mut noise = Noise(1);
            let hissed = steady(1.0, |t| tone(shape, hertz, t)).map(|v| v + 0.03 * noise.next());
            let off = worst(hertz, hissed);
            let least = if shape == 0 && hertz < 80.0 { 5.0 } else { 1.0 };
            assert!(off < least, "{shape} {hertz} in noise: {off}");
        }
    }
}

/// A string as it is plucked: partials that are stretched and die away, the high ones first, and a pick.
#[derive(Clone, Copy)]
struct Pluck {
    hertz: f64,
    at: f64,
    /// Where along the string it is plucked, and heard.
    places: [f64; 2],
    loud: f64,
    /// How long it rings.
    rings: f64,
}

const PLUCK: Pluck = Pluck {
    hertz: 82.41,
    at: 0.1,
    places: [0.15, 0.12],
    loud: 0.4,
    rings: 1.5,
};

/// So many seconds of one string. Each pluck leaves so much of what was there.
fn string(seconds: f64, plucks: &[Pluck], left: f64) -> Vec<f64> {
    let mut all = vec![0.0; (seconds * SECOND) as usize];
    for p in plucks {
        let first = (p.at * SECOND) as usize;
        for (i, v) in all[first..].iter_mut().enumerate() {
            *v *= left + (1.0 - left) * (-(i as f64) / 96.0).exp();
        }
        for k in (1..40).map(f64::from).filter(|k| k * p.hertz < 9000.0) {
            let hertz = k * p.hertz * (1.0 + 5e-5 * k * k).sqrt();
            let [plucked, heard] = p.places.map(|at| (PI * k * at).sin());
            let fall = (1.0 + 0.15 * k.powf(1.5)) * (p.hertz / 110.0).sqrt() / p.rings;
            // A sine that dies away, one sample from the two before.
            let (turn, each) = (TAU * hertz / SECOND, (-fall / SECOND).exp());
            let (b, c) = (2.0 * each * turn.cos(), -each * each);
            let mut held = [0.0, -turn.sin() / each];
            for v in &mut all[first..] {
                *v += p.loud * plucked * heard / k * held[0];
                held = [b * held[0] + c * held[1], held[0]];
            }
        }
        let mut noise = Noise(5 + first as u32);
        let mut thin = [0.0; 2];
        for (i, v) in all[first..].iter_mut().take(1440).enumerate() {
            thin[0] += (noise.next() - thin[0]) * 0.5;
            thin[1] += (thin[0] - thin[1]) * 0.1;
            *v += 0.4 * p.loud * (thin[0] - thin[1]) * (-(i as f64) / 144.0).exp();
        }
    }
    all
}

/// Wherever it is plucked and heard, a string is one note, the right one, from the low B of a bass up. And how
/// long it takes to know.
#[test]
fn a_pluck_is_one_note() {
    for (hertz, soon) in [
        (30.87, 0.072),
        (41.2, 0.064),
        (82.41, 0.052),
        (110.0, 0.040),
        (196.0, 0.024),
        (329.63, 0.018),
        (440.0, 0.016),
        (880.0, 0.016),
        (1318.5, 0.016),
    ] {
        for places in [
            [0.13, 0.21],
            [0.25, 0.1],
            [0.45, 0.07],
            [0.08, 0.24],
            [0.48, 0.5],
            [0.06, 0.05],
        ] {
            let pluck = Pluck {
                hertz,
                places,
                ..PLUCK
            };
            let said = hear(string(0.9, &[pluck], 0.0).into_iter());
            let key = key_of(hertz, 440.0).round() as i32;
            assert_eq!(keys(&said), [key], "{hertz} {places:?}: {said:?}");
            let late = said[0].0 - 0.1;
            assert!(late < soon, "{hertz} {places:?}: {late}");
        }
    }
    // As a pick and a pickup mostly are.
    for (hertz, soon) in [(82.41, 0.030), (440.0, 0.016)] {
        let said = hear(string(0.5, &[Pluck { hertz, ..PLUCK }], 0.0).into_iter());
        assert!(said[0].0 - 0.1 < soon, "{hertz}: {}", said[0].0 - 0.1);
    }
}

/// It rings for eight seconds, and while its overtones die it is that one note.
#[test]
fn a_long_note_is_no_octave() {
    for hertz in [41.2, 164.8, 440.0] {
        let pluck = Pluck {
            hertz,
            rings: 5.0,
            ..PLUCK
        };
        let said = hear(string(8.0, &[pluck], 0.0).into_iter());
        let key = key_of(hertz, 440.0).round() as i32;
        assert_eq!(keys(&said), [key], "{said:?}");
    }
}

/// The same note picked again is a note again, each time, up to eleven a second and while the last still
/// rings.
#[test]
fn a_note_is_struck_again() {
    for hertz in [41.2, 82.41, 196.0, 440.0] {
        for (rate, left) in [(2.0, 0.7), (5.0, 0.3), (8.0, 0.3), (11.0, 0.05)] {
            let pluck = |i: i32| Pluck {
                hertz,
                at: 0.1 + f64::from(i) / rate,
                ..PLUCK
            };
            let plucks: Vec<Pluck> = (0..10).map(pluck).collect();
            let said = hear(string(0.3 + 10.0 / rate, &plucks, left).into_iter());
            let key = key_of(hertz, 440.0).round() as i32;
            assert_eq!(keys(&said), [key; 10], "{hertz} {rate} {left}: {said:?}");
        }
    }
}

/// A run up an octave and back at twelve notes a second.
#[test]
fn a_run_is_its_notes() {
    for base in [40, 64] {
        for left in [0.0, 0.1] {
            let run = [0, 3, 5, 7, 12, 10, 7, 5, 3, 0].map(|up| base + up);
            let plucks = run.iter().enumerate().map(|(i, key)| Pluck {
                hertz: pitch_of(f64::from(*key), 440.0),
                at: 0.1 + i as f64 / 12.0,
                ..PLUCK
            });
            let said = hear(string(1.0, &plucks.collect::<Vec<_>>(), left).into_iter());
            assert_eq!(keys(&said), run, "{said:?}");
        }
    }
}

/// A note at 82 Hz that goes so many semitones off by the second, and dies slowly.
fn bent(off: impl Fn(f64) -> f64) -> Vec<(f64, Option<(i32, Why)>)> {
    let mut turn = 0.0;
    let sound = (0..96_000).map(|i| {
        let t = i as f64 / SECOND;
        turn += 82.41 * f64::exp2(off(t) / 12.0) / SECOND;
        let loud = 0.3 * (-t / 2.0).exp() * (1.0 - (-t / 0.005).exp());
        let overtones = (1..16).map(f64::from);
        loud * overtones.map(|k| (TAU * k * turn).sin() / k).sum::<f64>()
    });
    hear(sound.collect::<Vec<_>>().into_iter())
}

/// A vibrato is one note, half a semitone either way too. A bend is the notes it goes over, a hammer-on the
/// one it goes to, and so is an octave that stays.
#[test]
fn a_note_is_held_to() {
    assert_eq!(keys(&bent(|t| 0.3 * (TAU * 5.5 * t).sin())), [40]);
    assert_eq!(keys(&bent(|t| 0.55 * (TAU * 5.5 * t).sin())), [40]);
    let up = bent(|t| ((t - 1.0) / 0.3).clamp(0.0, 1.0) * 2.0);
    assert_eq!(keys(&up), [40, 41, 42]);
    assert!(up[1..].iter().all(|(_, said)| said.unwrap().1 == Why::Bent));
    let leaps = |to: f64| bent(move |t| if t > 1.0 { to } else { 0.0 });
    assert_eq!(keys(&leaps(2.0)), [40, 42]);
    assert_eq!(keys(&leaps(12.0)), [40, 52]);
}

/// Silence, a hiss and what is under the gate are no note, and one that is stopped ends.
#[test]
fn what_is_no_note_says_nothing() {
    let mut noise = Noise(3);
    assert_eq!(hear(steady(1.0, |_| 0.0)), []);
    assert_eq!(hear(steady(1.0, |_| 0.5)), []);
    assert_eq!(hear(steady(2.0, |_| 1.0).map(|_| 0.1 * noise.next())), []);
    assert_eq!(hear(steady(1.0, |t| 0.01 * tone(1, 110.0, t))), []);
    let stopped = hear(steady(
        1.0,
        |t| if t < 0.5 { tone(1, 110.0, t) } else { 0.0 },
    ));
    assert_eq!(stopped.len(), 2, "{stopped:?}");
    assert!((0.5..0.55).contains(&stopped[1].0), "{stopped:?}");
}

/// A swell is one note and is not struck again as it grows.
#[test]
fn a_swell_is_one_note() {
    for long in [0.05, 0.2, 1.0] {
        let said = hear(steady(1.5, |t| {
            (t / long).min(1.0).powi(2) * tone(1, 196.0, t)
        }));
        assert_eq!(keys(&said), [55], "{long}: {said:?}");
    }
}

/// A saw with a sharp edge that goes on for five seconds is one note, whatever part of a sample its period
/// ends on.
#[test]
fn a_saw_is_one_note() {
    for i in (0..60).step_by(5) {
        let hertz = 41.0 * f64::exp2(f64::from(i) / 12.0 + 0.003 * f64::from(i % 7));
        // The edge is two samples wide.
        let (mut turn, each) = (0.0, hertz / SECOND);
        let said = hear(steady(5.0, |_| 0.0).map(|_| {
            turn = f64::fract(turn + each);
            let past = |turn: f64| (1.0 - turn / each).max(0.0).powi(2);
            0.5 * (2.0 * turn - 1.0 + past(turn) - past(1.0 - turn))
        }));
        let key = key_of(hertz, 440.0).round() as i32;
        assert_eq!(keys(&said), [key], "{hertz}: {said:?}");
    }
}

/// A sound that is turned up within a frame is one note, wherever in its wave that is.
#[test]
fn a_turned_knob_is_one_note() {
    for hertz in [41.2, 82.41, 111.9, 196.0, 440.0] {
        for i in 0..8 {
            let from = 0.3 + f64::from(i) * 0.002_87;
            let said = hear(steady(1.0, |t| {
                ((t - from) * 60.0).clamp(0.0, 1.0) * tone(1, hertz, t)
            }));
            let key = key_of(hertz, 440.0).round() as i32;
            assert_eq!(keys(&said), [key], "{hertz} {from}: {said:?}");
        }
    }
}

/// A bass as a synth plays it: a saw that dies away while a filter with a peak closes over it, and is cut off. It
/// is read right to 2 cents within a tenth of a second and to the end.
#[test]
fn a_filter_that_closes_does_not_bend_it() {
    for key in [36, 43, 46, 48] {
        let hertz = pitch_of(f64::from(key), 440.0);
        for long in [0.15, 0.2] {
            let (mut turn, mut low, mut band) = (0.0, 0.0, 0.0);
            let mut ear = Ear::default();
            // While it sounds, and then what it is left at.
            let (mut read, mut last) = (Vec::new(), 0.0);
            for i in 0..14_400 {
                let t = f64::from(i) / SECOND;
                let cutoff = 400.0 + 1500.0 * (-t / 0.08).exp();
                turn = f64::fract(turn + hertz / SECOND);
                // In two halves of a sample each, so that it holds.
                let go = PI * cutoff / SECOND;
                for _ in 0..2 {
                    low += go * band;
                    band += go * (2.0 * turn - 1.0 - low - 0.2 * band);
                }
                let gate = ((long - t) / 0.003).clamp(0.0, 1.0);
                ear.hears((0.2 * low * (-t / 0.2).exp() * gate) as f32, &SET);
                if let Some(reading) = ear.reading() {
                    last = 100.0 * (key_of(reading.pitch, 440.0) - f64::from(key));
                    read.extend((t > 0.1 && t < long).then_some(last));
                }
            }
            assert!(read.len() > 2000 && ear.reading().is_none(), "{key} {long}");
            read.push(last);
            let most = read.iter().fold(0.0f64, |a, v| a.max(v.abs()));
            assert!(most < 2.0, "{key} {long}: {most}");
        }
    }
}

/// The A may be another, and everything goes by it.
#[test]
fn the_reference_moves_it_all() {
    let set = Set {
        reference: 415.0,
        ..SET
    };
    let mut ear = Ear::default();
    for x in steady(0.5, |t| tone(1, 415.0, t)) {
        ear.hears(x as f32, &set);
    }
    let reading = ear.reading().unwrap();
    assert_eq!(reading.key, 69);
    assert!((key_of(reading.pitch, 415.0) - 69.0).abs() < 0.001);
}

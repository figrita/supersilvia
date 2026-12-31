// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::nodes::action::Edge;
use crate::nodes::sound::bench::{Bench, level, peak, power_at};

/// Notes to play one with: when in samples, how long, which key, and whether it is an accent.
type Is = (i64, i64, f64, bool);

fn hertz(key: f64) -> f64 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

/// One that plays these, each a voice of its own.
fn playing(notes: &[Is]) -> Bench {
    let mut bench = Bench::new("computerbass");
    let of = |f: fn(&Is) -> f64| notes.iter().map(f).collect::<Vec<_>>();
    bench.list("pitch", &of(|note| hertz(note.2)));
    bench.list("velocity", &of(|note| if note.3 { 1.0 } else { 0.6 }));
    let (under, many) = (bench.under, notes.len());
    for (i, (at, long, ..)) in notes.iter().enumerate() {
        let item = (i as u8, many);
        bench.press_item((under, "gate"), item, *at, Edge::Down);
        bench.press_item((under, "gate"), item, at + long, Edge::Up);
    }
    bench.set("level", 1.0);
    bench.keep("drive", 0.0);
    bench
}

/// The filter as wide open as it goes, and hardly moved.
fn open(bench: &mut Bench) {
    for (key, value) in [
        ("tuned", 5000.0),
        ("resonance", 0.0),
        ("envMod", 0.0),
        ("accent", 0.0),
    ] {
        bench.keep(key, value);
    }
    bench.set("cutoff", 2.0);
}

/// The Hz of what is nearest `near` in a stretch, by how its phase goes on from one half to the other.
fn tuned(sound: &[f32], near: f64) -> f64 {
    let half = sound.len() / 2;
    let phase = |from: usize| {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in sound[from..from + half].iter().enumerate() {
            let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / half as f64).cos();
            let turn = std::f64::consts::TAU * near * (from + i) as f64 / 48_000.0;
            re += f64::from(*v) * window * turn.cos();
            im -= f64::from(*v) * window * turn.sin();
        }
        im.atan2(re) / std::f64::consts::TAU
    };
    let by = phase(half) - phase(0);
    near + (by - by.round()) * 48_000.0 / half as f64
}

/// A new node is the first preset, and a preset sets the synth and nothing of the line.
#[test]
fn a_new_node_is_the_first_preset() {
    let bench = Bench::new("computerbass");
    let node = bench.graph.get(bench.under).unwrap();
    let first = presets::settings(0);
    for (key, value) in &first.controls {
        assert_eq!(node.number(key), *value, "{key}");
    }
    for (key, value) in &first.options {
        assert_eq!(node.option(key), value, "{key}");
    }
    assert!(presets::NAMES.len() <= 12);
    for preset in 0..presets::NAMES.len() {
        for (key, value) in presets::settings(preset).controls {
            let range = crate::nodes::default_range(node, key).unwrap();
            assert!((range.min..=range.max).contains(&value), "{preset} {key}");
            assert!(NUMBERS[CUTOFF..=VOLUME].iter().any(|n| n.key == key));
        }
    }
    let scales = pitchsnap::SCALES.iter().map(|(name, _)| *name);
    assert!(scales.eq(SCALES.iter().map(|(name, _)| *name)));
}

/// Within a cent on every key it plays, and Tuning moves it by semitones.
#[test]
fn it_is_in_tune() {
    for key in [24.0, 36.0, 48.0, 60.0, 72.0] {
        let mut bench = playing(&[(0, 200_000, key, false)]);
        open(&mut bench);
        bench.option("waveform", if key < 40.0 { "square" } else { "saw" });
        let sound = bench.play(2.0);
        let cents = 1200.0 * (tuned(&sound[9600..], hertz(key)) / hertz(key)).log2();
        assert!(cents.abs() < 1.0, "{cents} cents at {key}");
        bench.keep("tune", 7.0);
        let sound = bench.play(2.0);
        let want = hertz(key + 7.0);
        let cents = 1200.0 * (tuned(&sound[9600..], want) / want).log2();
        assert!(cents.abs() < 1.0, "{cents} cents at {key} and 7");
    }
}

/// What is not a harmonic is 60 dB and more under the note, on a high one with all the Drive there is.
#[test]
fn nothing_folds_back() {
    for (wave, drive) in [("saw", 0.0), ("square", 0.0), ("saw", 1.0)] {
        // Between two keys, so that what folds does not come to lie on a harmonic.
        let key = 83.37;
        let mut bench = playing(&[(0, 200_000, key, false)]);
        open(&mut bench);
        bench.option("waveform", wave);
        bench.keep("drive", drive);
        let sound = bench.play(1.5);
        let sound = &sound[24_000..];
        let first = power_at(sound, hertz(key));
        let mut worst: f64 = 0.0;
        for i in 1..14 {
            for part in [0.25, 0.4, 0.5, 0.6, 0.75] {
                worst = worst.max(power_at(sound, hertz(key) * (f64::from(i) + part)));
            }
        }
        let db = 10.0 * (worst / first).log10();
        assert!(db < -60.0, "{wave} {drive}: {db} dB");
    }
}

/// The highest note's own pitch in a stretch of so many turns, by where it comes up through 0.
fn turns(sound: &[f32]) -> Vec<(f64, f64)> {
    let ups: Vec<f64> = (1..sound.len())
        .filter(|&i| sound[i - 1] < 0.0 && sound[i] >= 0.0)
        .map(|i| i as f64 - f64::from(sound[i]) / f64::from(sound[i] - sound[i - 1]))
        .collect();
    let each = ups.windows(2);
    each.map(|up| (f64::midpoint(up[0], up[1]), 48_000.0 / (up[1] - up[0])))
        .collect()
}

/// **A slide is 22 ms to within a third of the way, whatever the interval**, and over in about 60, up and
/// down, and no envelope begins again in it. Notes that do not overlap do not slide.
#[test]
fn a_slide_takes_as_long_for_any_interval() {
    let at = 24_000;
    for (from, to) in [(60.0, 72.0), (60.0, 63.0), (72.0, 48.0)] {
        // The second goes down before the first is let go of.
        let mut bench = playing(&[(0, at + 1, from, false), (at, 40_000, to, false)]);
        open(&mut bench);
        // So dull that it comes up through 0 once a turn.
        bench.keep("tuned", 250.0);
        bench.set("cutoff", 0.0);
        let sound = bench.play(1.2);
        let all = turns(&sound);
        let part = |ms: f64| {
            let place = at as f64 + ms * 48.0;
            let near = |t: &&(f64, f64)| (t.0 - place).abs();
            let pitch = all
                .iter()
                .min_by(|a, b| near(a).total_cmp(&near(b)))
                .unwrap()
                .1;
            (69.0 + 12.0 * (pitch / 440.0).log2() - from) / (to - from)
        };
        assert!(
            (part(22.0) - 0.632).abs() < 0.12,
            "{from} to {to}: {}",
            part(22.0)
        );
        assert!(
            (part(66.0) - 0.95).abs() < 0.05,
            "{from} to {to}: {}",
            part(66.0)
        );
        assert!(part(-20.0).abs() < 0.03);
        assert!((part(200.0) - 1.0).abs() < 0.03);
    }
    let mut bench = playing(&[(0, at - 10, 60.0, false), (at, 40_000, 72.0, false)]);
    open(&mut bench);
    bench.keep("tuned", 250.0);
    bench.set("cutoff", 0.0);
    let sound = bench.play(1.0);
    let of = turns(&sound).into_iter().find(|t| t.0 > at as f64 + 480.0);
    assert!((of.unwrap().1 / hertz(72.0) - 1.0).abs() < 0.03, "{of:?}");
}

/// A note that is slid to goes on in the envelopes of the one before; one that is struck opens the
/// filter again.
#[test]
fn a_slide_begins_no_envelope() {
    let at = 19_200;
    let bright = |notes: &[Is]| {
        let mut bench = playing(notes);
        bench.keep("tuned", 300.0);
        bench.keep("envMod", 0.8);
        bench.keep("decay", 0.2);
        bench.keep("resonance", 0.5);
        let sound = bench.play(0.6);
        let part = &sound[at as usize + 300..at as usize + 2700];
        (8..20)
            .map(|i| power_at(part, hertz(48.0) * f64::from(i)))
            .sum::<f64>()
    };
    let slid = bright(&[(0, at + 1, 48.0, false), (at, 9000, 48.0, false)]);
    let struck = bright(&[(0, at - 2000, 48.0, false), (at, 9000, 48.0, false)]);
    assert!(struck > slid * 30.0, "{struck} struck, {slid} slid");
}

/// An accent is louder and shorter, by its knob.
#[test]
fn an_accent_is_louder_and_brighter() {
    let sound = |accent: bool, knob: f64| {
        let mut bench = playing(&[(0, 6000, 45.0, accent)]);
        bench.keep("accent", knob);
        bench.keep("decay", 1.0);
        bench.play(0.3)
    };
    let (plain, half, full) = (sound(false, 1.0), sound(true, 0.5), sound(true, 1.0));
    let loud = |sound: &[f32]| level(&sound[..5000]);
    assert!(
        loud(&half) > loud(&plain) * 1.15,
        "{} {}",
        loud(&half),
        loud(&plain)
    );
    assert!(
        loud(&full) > loud(&half) * 1.1,
        "{} {}",
        loud(&full),
        loud(&half)
    );
    assert_eq!(sound(false, 0.2), plain, "the knob is of accents alone");
}

/// **Accents one after another climb.** What the capacitor holds has not gone by the next, so the filter
/// opens further each time, and comes to rest at a height; after a rest it begins from the foot again.
#[test]
fn accents_pile_up() {
    // The 16th notes of 125 beats a minute, a gate of 3½ sixths of each.
    let step = 5760;
    let gate = 3360;
    let notes: Vec<Is> = (0..6).map(|i| (i * step, gate, 36.0, true)).collect();
    let mut late = notes.clone();
    late.push((6 * step + 48_000, gate, 36.0, true));
    let mut bench = playing(&late);
    bench.keep("resonance", 0.95);
    bench.keep("accent", 1.0);
    bench.keep("tuned", 314.0);
    bench.keep("envMod", 0.2);
    let sound = bench.play(2.0);
    // How bright each is as it begins, over where the filter is.
    let bright = |at: i64| {
        let part = &sound[at as usize + 200..at as usize + 2600];
        let high = (50..90).map(|i| power_at(part, hertz(36.0) * f64::from(i)));
        high.sum::<f64>().sqrt()
    };
    let each: Vec<f64> = late.iter().map(|note| bright(note.0)).collect();
    assert!(each[1] > each[0] * 1.2, "{each:?}");
    assert!(each[2] > each[1] * 1.02, "{each:?}");
    let rests = each[5] / each[4];
    assert!((rests - 1.0).abs() < 0.05, "it comes to rest: {each:?}");
    let again = each[6] / each[0];
    assert!((again - 1.0).abs() < 0.1, "and begins again: {each:?}");
}

/// The end of the gate cuts a note off, and a held one falls slowly.
#[test]
fn a_gate_ends_a_note() {
    let mut bench = playing(&[(0, 24_000, 45.0, false)]);
    open(&mut bench);
    let sound = bench.play(1.3);
    let at = |from: usize| level(&sound[from..from + 2400]);
    let falls = at(21_000) / at(2400);
    assert!((0.6..0.85).contains(&falls), "{falls} left after 0.4 s");
    assert!(at(26_400) < at(21_000) * 1e-2);
    assert_eq!(peak(&sound[55_000..]), 0.0, "nothing is left of it");
}

/// Every knob at either end, in every pair with a waveform, played hard: it is a sound, under full by
/// what a Level of 0.3 leaves, and not silence.
#[test]
fn no_setting_breaks_it() {
    let notes: Vec<Is> = (0..8)
        .map(|i| (i * 4000, 4200, 24.0 + 7.0 * (i % 6) as f64, i % 2 == 0))
        .collect();
    let ends = |i: usize, bits: usize| (bits >> i) & 1 == 1;
    for bits in 0..128 {
        for wave in ["saw", "square"] {
            let mut bench = playing(&notes);
            bench.option("waveform", wave);
            for (i, input) in NUMBERS[CUTOFF..=VOLUME].iter().enumerate() {
                let node = bench.graph.get(bench.under).unwrap();
                let range = crate::nodes::default_range(node, input.key).unwrap();
                let value = match (input.key, ends(i, bits)) {
                    ("volume", _) => 1.0,
                    (_, true) => range.max,
                    _ => range.min,
                };
                bench.keep(input.key, f64::from(value));
            }
            let loud = peak(&bench.play(0.6));
            assert!((0.05..3.3).contains(&loud), "{bits:07b} {wave}: {loud}");
        }
    }
}

/// Cutoff is moved at every sample by a sound, from one end to the other, and stays a sound.
#[test]
fn a_sound_moves_the_cutoff() {
    let mut bench = playing(&[(0, 40_000, 45.0, true)]);
    bench.keep("resonance", 1.0);
    let still = bench.play(0.6);
    let tone = bench.add("tone");
    bench.set_of(tone, "pitch", 700.0);
    bench.set_of(tone, "level", 1.0);
    let wide = bench.add("multiply");
    bench.cable(tone, "sound", wide, "a");
    bench.set_of(wide, "b", 4.0);
    bench.cable(wide, "output", bench.under, "cutoff");
    let moved = bench.play(0.6);
    assert_ne!(still, moved);
    assert!(peak(&moved) < 3.5, "{}", peak(&moved));
    assert!(level(&moved) > 0.02);
}

/// The same to the bit however it is cut, its own notes too.
#[test]
fn it_is_the_same_however_it_is_cut() {
    let notes: Vec<Is> = (0..5)
        .map(|i| (i * 3001, 3100, 36.0 + i as f64, i == 2))
        .collect();
    let bench = playing(&notes);
    let whole = bench.play(0.4);
    assert!(peak(&whole) > 0.1);
    for cut in [1, 63, 64, 800] {
        assert!(bench.play_by(0.4, cut).0 == whole, "{cut}");
    }
}

/// How loud each preset is, on one line.
#[test]
fn the_presets_are_as_loud_as_one_another() {
    let notes: Vec<Is> = (0..12)
        .map(|i| {
            let key = [33.0, 33.0, 45.0, 36.0, 33.0, 40.0][i as usize % 6];
            (
                i * 5760,
                if i % 4 == 1 { 5800 } else { 3360 },
                key,
                i % 3 == 0,
            )
        })
        .collect();
    let loud = |place: usize| {
        let mut bench = playing(&notes);
        let to = presets::settings(place);
        for (key, value) in to.options {
            bench.option(key, &value);
        }
        for (key, value) in to.controls {
            bench.keep(key, f64::from(value));
        }
        let sound = bench.play(1.4);
        (level(&sound), peak(&sound))
    };
    let all: Vec<_> = (0..presets::NAMES.len()).map(loud).collect();
    for (i, (level, peak)) in all.iter().enumerate() {
        assert!(
            (0.13..0.2).contains(level),
            "{}: {level}",
            presets::NAMES[i].1
        );
        assert!((0.3..1.1).contains(peak), "{}: {peak}", presets::NAMES[i].1);
    }
}

/// It comes back after as many steps as its line repeats in, of a bar of sixteen.
#[test]
fn it_repeats_as_its_line_does() {
    let mut bench = Bench::new("computerbass");
    let of = |bench: &Bench| bars(bench.graph.get(bench.under).unwrap());
    assert_eq!(of(&bench), Some(1.0));
    bench.keep("steps", 12.0);
    assert_eq!(of(&bench), Some(0.75));
}

/// The line that is rolled is by the node's own numbers and choices.
#[test]
fn a_roll_goes_by_the_face() {
    let mut bench = Bench::new("computerbass");
    bench.option("scale", "pentatonic");
    bench.option("root", "ds");
    bench.keep("rollNotes", 0.5);
    let node = bench.graph.get(bench.under).unwrap();
    for seed in 0..40 {
        let line = Line::read(Some(&rolled(node, seed)));
        let lit = line.steps.iter().filter(|s| s.kind == line::Kind::Note);
        assert_eq!(lit.count(), 8);
        for step in &line.steps {
            assert!(
                [0, 2, 4, 7, 9].contains(&((step.key() + 9) % 12)),
                "{step:?}"
            );
        }
    }
}

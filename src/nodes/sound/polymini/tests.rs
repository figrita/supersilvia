// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::nodes::action::Edge;
use crate::nodes::sound::bench::{Bench, level, peak, power_at};

fn set_to(bench: &mut Bench, preset: usize) {
    let to = presets::settings(preset);
    for (key, value) in to.options {
        bench.option(key, &value);
    }
    for (key, value) in to.controls {
        bench.keep(key, f64::from(value));
    }
}

/// One sine-like oscillator with the filter wide open, that stays up while it is held.
fn plain() -> Bench {
    let mut bench = Bench::new("polymini");
    bench.option("range1", "8");
    bench.option("wave1", "triangle");
    for (place, value) in [
        (MIX_1, 0.8),
        (MIX_2, 0.0),
        (MIX_3, 0.0),
        (DRIVE, 0.0),
        (TUNED, 18_000.0),
        (RESONANCE, 0.5),
        (CONTOUR, 0.0),
        (TRACK, 0.0),
        (LOUD_SUSTAIN, 1.0),
        (DRIFT, 0.0),
        (HARD_LOUD, 0.0),
        (HARD_FILTER, 0.0),
    ] {
        bench.keep(NUMBERS[place].key, value);
    }
    bench.set("level", 1.0);
    bench
}

/// A new node is the first preset, and a preset sets all there is and nothing past its range.
#[test]
fn a_new_node_is_the_first_preset() {
    let bench = Bench::new("polymini");
    let node = bench.graph.get(bench.under).unwrap();
    let first = presets::settings(0);
    assert_eq!(first.controls.len(), DEF.hidden.len());
    // All but the heading and Mono, which is how it is played.
    assert_eq!(first.options.len(), DEF.options.len() - 2);
    for (key, value) in &first.controls {
        assert_eq!(node.number(key), *value, "{key}");
    }
    for (key, value) in &first.options {
        assert_eq!(node.option(key), value, "{key}");
    }
    for preset in 0..presets::NAMES.len() {
        let to = presets::settings(preset);
        for (key, value) in to.controls {
            let range = crate::nodes::default_range(node, key).unwrap();
            assert!((range.min..=range.max).contains(&value), "{preset} {key}");
        }
        for (key, value) in to.options {
            assert!(crate::nodes::option_is_valid(&DEF, key, &value), "{key}");
        }
    }
}

/// The note, each range an octave from the next, and Tune in semitones.
#[test]
fn it_is_in_tune() {
    for (feet, tune, hertz) in [
        ("8", 0.0, 220.0),
        ("16", 0.0, 110.0),
        ("4", 0.0, 440.0),
        ("8", 12.0, 440.0),
        ("8", 7.0, 329.63),
    ] {
        let mut bench = plain();
        bench.set("pitch", 220.0);
        bench.option("range1", feet);
        bench.keep("tune1", tune);
        bench.press("gate", 0, Edge::Down);
        let sound = bench.play(1.0);
        let sound = &sound[9600..];
        let there = power_at(sound, hertz);
        for beside in [0.96, 1.04] {
            assert!(there > 100.0 * power_at(sound, hertz * beside), "{feet}");
        }
        assert!(there > 0.001, "{feet} {tune}: {there}");
    }
}

/// Every wave is about 0 and as loud as the others within reason, and the third one hears no keys
/// where it is free.
#[test]
fn every_wave_is_even() {
    for (shape, _) in SHAPES {
        let mut bench = plain();
        bench.option("wave1", shape);
        bench.press("gate", 0, Edge::Down);
        let sound = bench.play(1.1);
        let sound = &sound[4800..];
        let mean: f32 = sound.iter().sum::<f32>() / sound.len() as f32;
        assert!(mean.abs() < 0.01, "{shape} {mean}");
        assert!((0.1..0.8).contains(&level(sound)), "{shape}");
    }
    let mut bench = plain();
    bench.keep("mix1", 0.0);
    bench.keep("mix3", 0.8);
    bench.option("range3", "8");
    bench.option("wave3", "triangle");
    bench.option("keys3", "off");
    bench.set("pitch", 880.0);
    bench.press("gate", 0, Edge::Down);
    let sound = bench.play(1.0);
    assert!(power_at(&sound[9600..], 261.63) > 100.0 * power_at(&sound[9600..], 880.0));
}

/// The filter takes off what is over it, Cutoff moves it by octaves, and Key Track with the note.
#[test]
fn the_filter_is_where_it_says() {
    let high = |tuned: f64, by: f64, track: f64, pitch: f64| {
        let mut bench = plain();
        bench.option("wave1", "saw");
        bench.set("pitch", pitch);
        bench.keep("tuned", tuned);
        bench.keep("track", track);
        bench.set("cutoff", by);
        bench.press("gate", 0, Edge::Down);
        let sound = bench.play(1.0);
        let sound = &sound[9600..];
        let at = |n: f64| power_at(sound, pitch * n).sqrt();
        20.0 * (at(8.0) / at(1.0)).log10()
    };
    let open = high(18_000.0, 0.0, 0.0, 261.63);
    let shut = high(1000.0, 0.0, 0.0, 261.63);
    assert!(shut < open - 18.0, "{open} {shut}");
    let moved = high(500.0, 1.0, 0.0, 261.63);
    assert!((moved - shut).abs() < 0.5, "{moved} {shut}");
    let still = high(1000.0, 0.0, 0.0, 523.25);
    let tracked = high(1000.0, 0.0, 1.0, 523.25);
    assert!((tracked - shut).abs() < 1.5, "{tracked} {shut}");
    assert!(still < tracked - 4.0, "{still} {tracked}");
}

/// It starts on its sample, comes down to Sustain, and is gone after its Release, to nothing at all;
/// and none of it clicks.
#[test]
fn it_takes_the_times_it_says() {
    for (release, decay, gone) in [("off", 0.3, 0.1), ("on", 0.3, 0.8)] {
        let mut bench = plain();
        bench.option("release", release);
        bench.keep("loudAttack", 0.05);
        bench.keep("loudDecay", decay);
        bench.keep("loudSustain", 0.5);
        bench.press("gate", 4800, Edge::Down);
        bench.press("gate", 4800 + 48_000, Edge::Up);
        let sound = bench.play(3.0);
        let part = |from: f64| &sound[(from * 48_000.0) as usize..][..2400];
        assert!(sound[..4800].iter().all(|v| *v == 0.0));
        let (top, held) = (peak(part(0.13)), peak(part(1.0)));
        assert!((held / top - 0.5).abs() < 0.08, "{top} {held}");
        assert!(peak(&sound[4800..4800 + 600]) < 0.7 * top, "not up yet");
        let going = peak(part(1.12));
        assert_eq!(release == "on", going > 0.2 * held, "{release} {going}");
        let end = part(1.1 + gone);
        assert!(end.iter().all(|v| *v == 0.0), "{release} rings on");
        let leap = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(leap.fold(0.0, f32::max) < 0.05);
    }
}

/// A harder key is louder and brighter, though its Velocity comes after its Gate.
#[test]
fn a_harder_key_is_louder() {
    let play = |velocity: f64| {
        let mut bench = Bench::new("polymini");
        bench.set("velocity", velocity);
        bench.press("gate", 0, Edge::Down);
        bench.play(0.4)
    };
    let (soft, hard) = (play(0.2), play(1.0));
    assert!(level(&hard) > 1.8 * level(&soft));
    let bright = |sound: &[f32]| power_at(sound, 880.0) / power_at(sound, 55.0);
    assert!(bright(&hard) > 1.5 * bright(&soft));
}

/// Osc 3 at Lo wobbles the pitch of the others.
#[test]
fn a_slow_third_is_a_vibrato() {
    let mut bench = plain();
    bench.set("pitch", 440.0);
    bench.option("range3", "lo");
    bench.option("keys3", "off");
    bench.option("wave3", "triangle");
    bench.keep("tune3", 12.0);
    bench.press("gate", 0, Edge::Down);
    let steady = bench.play(1.5);
    bench.keep("toPitch", 1.0);
    let moved = bench.play(1.5);
    let at = |sound: &[f32], hz: f64| power_at(&sound[9600..], hz);
    assert!(at(&steady, 440.0) > 50.0 * at(&steady, 455.0));
    let beside: f64 = (0..12)
        .map(|i| at(&moved, 450.0 + 2.0 * f64::from(i)))
        .sum();
    assert!(beside > 0.2 * at(&moved, 440.0));
}

/// Each preset sounds, high and low, is not over full with a chord's worth of room, ends, and is the
/// same again; and they are about as loud as one another.
#[test]
fn every_preset_plays() {
    let mut louds = Vec::new();
    for (i, (_, name)) in presets::NAMES.iter().enumerate() {
        for pitch in [55.0, 261.63, 1046.5] {
            let mut bench = Bench::new("polymini");
            set_to(&mut bench, i);
            bench.set("pitch", pitch);
            bench.press("gate", 0, Edge::Down);
            bench.press("gate", 72_000, Edge::Up);
            let sound = bench.play(7.0);
            let loudest = sound[..72_000].chunks(4800).map(level).fold(0.0, f64::max);
            assert!(loudest > 0.015, "{name} at {pitch}: {loudest}");
            assert!(peak(&sound) < 0.75, "{name} at {pitch}: {}", peak(&sound));
            assert!(peak(&sound[6 * 48_000..]) < 0.001, "{name} rings on");
            assert_eq!(sound[..9600], bench.play_by(0.2, 77).0, "{name}");
            if pitch == 261.63 {
                louds.push((loudest, *name));
            }
        }
    }
    let of = |pick: fn(f64, f64) -> f64, from| louds.iter().map(|(l, _)| *l).fold(from, pick);
    let (quietest, loudest) = (of(f64::min, 1.0), of(f64::max, 0.0));
    assert!(loudest / quietest < 2.5, "{louds:.3?}");
}

/// A list at Pitch is a chord, of voices that are each a little off in their own way.
#[test]
fn a_chord_is_a_voice_an_item() {
    let mut bench = Bench::new("polymini");
    bench.list("pitch", &[220.0, 220.0, 330.0]);
    bench.press("gate", 0, Edge::Down);
    assert_eq!(bench.voices(bench.under), 3);
    let mut one = Bench::new("polymini");
    one.set("pitch", 220.0);
    one.press("gate", 0, Edge::Down);
    let (chord, alone) = (bench.play(0.5), one.play(0.5));
    let beside: Vec<f32> = chord.iter().zip(&alone).map(|(a, b)| a - 2.0 * b).collect();
    assert!(level(&beside) > 0.05);
}

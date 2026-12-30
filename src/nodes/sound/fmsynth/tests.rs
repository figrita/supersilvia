// SPDX-License-Identifier: AGPL-3.0-or-later

use super::algorithms::ALGORITHMS;
use super::presets::{PRESETS, Patch};
use super::*;
use crate::audio::engine::SECOND;
use crate::graph::ControlValue;
use crate::nodes::action::Edge;
use crate::nodes::sound::bench::{Bench, level, peak, power_at};

fn set(bench: &mut Bench, patch: &Patch) {
    let settings = patch.settings("glass");
    let node = bench.graph.get_mut(bench.under).unwrap();
    for (key, value) in settings.options {
        assert!(
            crate::nodes::option_is_valid(node.def, key, &value),
            "{key} {value}"
        );
        node.options.insert(key, value);
    }
    for (key, value) in settings.controls {
        let (key, fitted) = node.fitted(key, value);
        assert_eq!(
            fitted,
            ControlValue::Float(value),
            "{key} is out of its range"
        );
        node.controls.insert(key, fitted);
    }
}

fn preset(key: &str) -> &'static Patch {
    &PRESETS
        .iter()
        .find(|preset| preset.key == key)
        .expect(key)
        .patch
}

/// `patch` with a key down from 1000 for `held` seconds.
fn struck(patch: &Patch, hz: f64, held: f64) -> Bench {
    let mut bench = Bench::new("fmsynth");
    set(&mut bench, patch);
    bench.set("pitch", hz);
    bench.set("level", 1.0);
    bench.press("gate", 1000, Edge::Down);
    bench.press("gate", 1000 + (held * SECOND) as i64, Edge::Up);
    bench
}

/// A sine of one operator bent by a second at `index`, as loud as each line of it is by Bessel.
fn pair(level: i16) -> Patch {
    let mut patch = *preset("init");
    patch.operators[1].numbers[LEVEL] = level;
    patch.operators[1].numbers[COARSE] = 1;
    patch
}

/// It is on its sample, in tune, a sine, and silent once it is let go of.
#[test]
fn it_plays_a_note() {
    let sound = struck(preset("init"), 440.0, 0.5).play(1.5);
    assert!(sound[..1000].iter().all(|v| *v == 0.0));
    assert!(sound[1001..1100].iter().any(|v| *v != 0.0));
    let held = &sound[6000..20_000];
    let whole = level(held);
    // The first algorithm has two that are heard, and the other is silent.
    assert!((whole - 0.5).abs() < 0.01, "{whole}");
    assert!(power_at(held, 440.0) > 100.0 * power_at(held, 880.0));
    assert!(power_at(held, 440.0) > 20.0 * power_at(held, 446.0));
    assert!(sound[60_000..].iter().all(|v| *v == 0.0), "it is over");
}

/// The first algorithm bends 1 by 2: nothing at a Level of 0, and at 75 1.57 of a radian,
/// whose lines are as loud as Bessel says.
#[test]
fn an_operator_bends_another_as_far_as_a_dx7s() {
    let lines = |level: i16| {
        let mut patch = pair(level);
        patch.operators[1].numbers[COARSE] = 4;
        let sound = struck(&patch, 300.0, 1.0).play(0.9);
        [300.0, 1500.0, 2700.0].map(|hz| power_at(&sound[8000..40_000], hz))
    };
    let still = lines(0);
    assert!(still[1] < 1e-4 * still[0]);
    let [carrier, first, second] = lines(75);
    // At 4π·2^(-24/8) = 1.571: J0 is 0.472, J1 0.567 and J2 0.250.
    let near = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 0.06, "{a} is not {b}");
    near((first / carrier).sqrt(), 0.567 / 0.472);
    near((second / carrier).sqrt(), 0.250 / 0.472);
}

/// Brightness of 0 is what is heard alone, unbent.
#[test]
fn brightness_is_how_far_they_bend() {
    let bright = |to: f64| {
        let mut bench = struck(&pair(72), 300.0, 1.0);
        bench.set("brightness", to);
        let sound = bench.play(0.9);
        let part = &sound[8000..40_000];
        (600..4000)
            .step_by(300)
            .map(|hz| power_at(part, f64::from(hz)))
            .sum::<f64>()
            / power_at(part, 300.0)
    };
    assert!(bright(0.0) < 1e-4);
    assert!(bright(0.5) < bright(1.0) && bright(1.0) > 0.1);
}

/// A harder key is louder where Velocity is up, and is heard so though it says so 2 ms late.
#[test]
fn velocity_is_followed() {
    let loud = |sensitivity: i16, velocity: f64| {
        let mut patch = *preset("init");
        patch.operators[0].numbers[VELOCITY] = sensitivity;
        let mut bench = struck(&patch, 300.0, 1.0);
        bench.set("velocity", velocity);
        level(&bench.play(0.9)[8000..40_000])
    };
    assert!((loud(0, 0.2) / loud(0, 1.0) - 1.0).abs() < 1e-6);
    assert!(loud(7, 1.0) > 3.0 * loud(7, 0.2));
}

/// Every preset is heard at the bottom, the middle and the top, is in bounds, does not click, and ends.
#[test]
fn every_preset_plays_and_ends() {
    let checks = PRESETS.iter().map(|preset| {
        std::thread::spawn(move || {
            for hz in [55.0, 220.0, 880.0] {
                let sound = struck(&preset.patch, hz, 0.6).play(8.0);
                let (loud, most) = (level(&sound[1000..25_000]), peak(&sound));
                println!("{:>10} {hz:>4} level {loud:.3} peak {most:.3}", preset.key);
                assert!(loud > 0.03, "{} at {hz}: {loud}", preset.key);
                assert!(most < 1.6, "{} at {hz}: {most}", preset.key);
                let end = level(&sound[370_000..]);
                assert!(end < 1e-3, "{} at {hz} goes on: {end}", preset.key);
            }
        })
    });
    for check in checks.collect::<Vec<_>>() {
        check.join().unwrap();
    }
}

fn leap(sound: &[f32]) -> f32 {
    let leaps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
    leaps.fold(0.0, f32::max)
}

/// Struck again and again while it sounds, it has no step a sine as loud would not have, whether its
/// operators begin again with the key or go on.
#[test]
fn a_key_struck_again_does_not_click() {
    for key_sync in [true, false] {
        let patch = Patch {
            key_sync,
            ..*preset("init")
        };
        let mut bench = struck(&patch, 110.0, 9.0);
        for i in 1..20 {
            bench.press("gate", 1000 + i * 3137, Edge::Up);
            bench.press("gate", 1400 + i * 3137, Edge::Down);
        }
        let sound = bench.play(1.4);
        assert!(leap(&sound) < 0.05, "{key_sync}: {}", leap(&sound));
        assert!(peak(&sound) < 0.8, "{key_sync}: {}", peak(&sound));
    }
}

/// A note is the same after another as it is alone, whatever an operator that bends it was still at.
#[test]
fn a_note_after_a_silence_is_the_first_again() {
    let mut patch = pair(85);
    patch.operators[1].numbers[RATE] = 30;
    patch.operators[1].numbers[RATE + 3] = 20;
    let mut bench = struck(&patch, 220.0, 0.5);
    bench.press("gate", 97_000, Edge::Down);
    let sound = bench.play(2.5);
    assert!(sound[90_000..97_000].iter().all(|v| *v == 0.0));
    assert_eq!(sound[1000..20_000], sound[97_000..116_000]);
}

/// The operators wired another way while a note is held: no step in it.
#[test]
fn another_algorithm_does_not_click() {
    let mut patch = PRESETS[0].patch;
    patch.whole[ALGORITHM] = 5;
    let still = leap(&struck(&patch, 220.0, 9.0).play(0.6)[12_000..]);
    for at in 0..20 {
        let mut bench = struck(&patch, 220.0, 9.0);
        bench.turn("algorithm", 15_000 + at * 37, 32.0);
        let moved = leap(&bench.play(0.6)[12_000..]);
        assert!(moved < 2.0 * still, "{moved} {still}");
    }
}

/// A Rate under the range a DX7 has is the slowest there is.
#[test]
fn a_rate_under_none_is_the_slowest() {
    let mut patch = *preset("init");
    patch.operators[0].numbers[LEVEL_AT + 2] = 50;
    let with = |rate: f64| {
        let mut bench = struck(&patch, 220.0, 0.5);
        bench.keep("op1Rate3", rate);
        bench.play(0.4)
    };
    let slowest = with(0.0);
    assert!(peak(&slowest) > 0.1);
    for rate in [-2.0, -8.0, -99.0] {
        assert_eq!(with(rate), slowest, "{rate}");
    }
}

/// A chord is a voice a note, each struck by its own item, and is the same however it is cut.
#[test]
fn a_chord_is_the_same_to_the_bit() {
    let mut bench = Bench::new("fmsynth");
    bench.list("pitch", &[220.0, 277.0, 330.0]);
    for i in 0..3 {
        let at = 500 + i64::from(i) * 777;
        bench.press_item((bench.under, "gate"), (i, 3), at, Edge::Down);
    }
    let whole = bench.play(0.5);
    assert!(peak(&whole) > 0.05);
    assert_eq!(whole, bench.play_by(0.5, 100).0);
    assert_eq!(bench.voices(bench.under), 3);
}

/// An operator is bent by later ones alone, and every one is heard or bends one that is.
#[test]
fn every_algorithm_is_wired() {
    for (i, algorithm) in ALGORITHMS.iter().enumerate() {
        assert!(algorithm.heard != 0);
        for op in 0..OPERATORS {
            assert!(algorithm.targets(op).all(|to| to < op), "{}", i + 1);
            let bends = algorithm.targets(op).count() > 0;
            assert!(bends != algorithm.is_heard(op), "{} {op}", i + 1);
        }
        let (from, to) = algorithm.feedback;
        assert!(from <= to, "{}", i + 1);
    }
}

/// The names on the face are the presets', and a new node is the first of them.
#[test]
fn a_new_node_is_the_first_preset() {
    assert!(
        PRESETS
            .iter()
            .map(|v| v.key)
            .eq(presets::CHOICES.iter().map(|c| c.0))
    );
    let bench = Bench::new("fmsynth");
    let mut was = Bench::new("fmsynth");
    set(&mut was, &PRESETS[0].patch);
    let (new, set) = (bench.graph.get(bench.under), was.graph.get(was.under));
    assert_eq!(new.unwrap().controls, set.unwrap().controls);
    for option in new.unwrap().def.options {
        assert_eq!(
            new.unwrap().option(option.key),
            set.unwrap().option(option.key)
        );
    }
}

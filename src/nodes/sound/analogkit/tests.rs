// SPDX-License-Identifier: AGPL-3.0-or-later

use super::circuits::{
    BASS, CLAP, CLAVES, CLOSED_HAT, COWBELL, CYMBAL, MARACAS, OPEN_HAT, RIM, SKINS, SNARE, SQUARES,
    TOMS, VOLTS,
};
use super::*;
use crate::nodes::sound::bench::{Bench, level, peak, power_at};

/// One at full, with every drum as loud as it can be.
fn machine() -> Bench {
    let mut bench = Bench::new("analogkit");
    bench.set("level", 1.0);
    bench.set(AMOUNT, 1.0);
    for keys in &KEYS {
        bench.keep(keys.numbers[LEVEL], 1.0);
    }
    bench
}

fn hit(bench: &mut Bench, drum: usize, at: i64) {
    bench.press(KEYS[drum].play, at, Edge::Down);
}

/// One hit of a drum at the beginning, with some of its numbers changed.
fn one(drum: usize, seconds: f64, changed: &[(usize, f64)]) -> Vec<f32> {
    let mut bench = machine();
    for (number, value) in changed {
        bench.keep(KEYS[drum].numbers[*number], *value);
    }
    hit(&mut bench, drum, 0);
    bench.play(seconds)
}

fn is_silent(sound: &[f32]) -> bool {
    sound.iter().all(|v| *v == 0.0)
}

/// The volts from its lowest to its highest, a plain hit of the bass drum being 3.5.
fn volts(sound: &[f32]) -> f32 {
    let (low, high) =
        (sound.iter()).fold((0f32, 0f32), |(low, high), v| (low.min(*v), high.max(*v)));
    (high - low) * 3.5
}

/// Where the most of a sound is between two pitches, to a two hundredth.
fn pitch(sound: &[f32], from: f64, to: f64) -> f64 {
    let steps = 400.0 * (to / from).log2();
    let at = |i: f64| from * (to / from).powf(i / steps);
    let all = (0..=steps as usize).map(|i| at(i as f64));
    all.max_by(|a, b| power_at(sound, *a).total_cmp(&power_at(sound, *b)))
        .unwrap()
}

/// How loud a sound is over an octave round `hz`, in dB.
fn octave(sound: &[f32], hz: f64) -> f64 {
    let from = hz / 2f64.sqrt();
    let sum: f64 = (0..160)
        .map(|i| power_at(sound, from * 2f64.powf(f64::from(i) / 160.0)) * hz)
        .sum();
    10.0 * sum.log10()
}

/// The seconds until it is down to a tenth of its loudest, read in stretches of `long` samples over
/// eight hits.
fn seconds(drum: usize, long: usize, changed: &[(usize, f64)]) -> f64 {
    const APART: usize = 96_000;
    let mut bench = machine();
    for (number, value) in changed {
        bench.keep(KEYS[drum].numbers[*number], *value);
    }
    for i in 0..8 {
        hit(&mut bench, drum, (i * APART) as i64);
    }
    let sound = bench.play(16.0);
    let hits: Vec<&[f32]> = sound.chunks(APART).collect();
    let loud = |at: usize| -> f64 {
        let each = hits
            .iter()
            .map(|hit| level(&hit[at * long..][..long]).powi(2));
        each.sum::<f64>().sqrt()
    };
    let all: Vec<f64> = (0..APART / long).map(loud).collect();
    let top = all.iter().copied().fold(0.0, f64::max);
    let last = all.iter().rposition(|v| *v > top / 10.0).unwrap();
    ((last + 1) * long) as f64 / 48_000.0
}

/// The names stand for what the definition has in the same places.
#[test]
fn every_drums_names_are_its_own() {
    for (i, keys) in KEYS.iter().enumerate() {
        assert_eq!(DEF.input(keys.play).unwrap().label, keys.label);
        for (n, key) in keys.numbers.iter().enumerate() {
            assert_eq!(DEF.hidden[i * NUMBERS + n].key, *key);
        }
        for key in keys.tone.iter().chain(&keys.snappy) {
            assert!(DEF.hidden.iter().any(|input| input.key == *key), "{key}");
        }
        assert!(DEF.option(keys.out).is_some_and(|o| o.in_region));
    }
}

/// Every drum that has a pitch is at the one the service notes have.
#[test]
fn each_is_as_high_as_it_was_built() {
    // The notes have 56 for the bass drum, which is over its first turns, and the paper 49.5 for where
    // it comes to rest.
    for (drum, from, hz, near) in [
        (BASS, 12_000, 49.5, 0.02),
        (SNARE, 0, 238.0, 0.02),
        (RIM, 0, 455.0, 0.08),
        (CLAVES, 0, 2500.0, 0.01),
        (COWBELL, 0, 800.0, 0.01),
    ] {
        let sound = one(drum, 0.8, &[]);
        let got = pitch(&sound[from..], hz * 0.7, hz * 1.4);
        assert!((got / hz - 1.0).abs() < near, "{}: {got}", KEYS[drum].label);
    }
    let bass = one(BASS, 0.5, &[]);
    let first = pitch(&bass[300..3300], 40.0, 70.0);
    assert!((51.0..57.0).contains(&first), "{first}");
    for (i, skin) in SKINS.iter().enumerate() {
        let sound = one(TOMS + i, 0.8, &[]);
        let got = pitch(&sound[7200..], skin.hertz * 0.7, skin.hertz * 1.4);
        assert!((got / skin.hertz - 1.0).abs() < 0.03, "{i}: {got}");
        // And it comes down to that from higher, more so the harder it is hit.
        let first = pitch(&sound[..2400], skin.hertz * 0.7, skin.hertz * 1.6);
        assert!(first > got * 1.02, "{i}: {first} {got}");
    }
    let bell = one(COWBELL, 0.5, &[]);
    let other = pitch(&bell, 500.0, 600.0);
    assert!((other / SQUARES[4] - 1.0).abs() < 0.01, "{other}");
    let rim = one(RIM, 0.2, &[]);
    let other = pitch(&rim, 1300.0, 2100.0);
    assert!((other / 1667.0 - 1.0).abs() < 0.05, "{other}");
}

/// Every drum is down to a tenth in about the time the notes have. Of the cowbell they have 50 ms and
/// its parts 80, which is what a new one is.
#[test]
fn each_is_as_long_as_it_was_built() {
    let near = [
        (BASS, 0.3, 0.1),
        (SNARE, 0.06, 0.15),
        (RIM, 0.01, 0.2),
        (CLAVES, 0.025, 0.1),
        (CLAP, 0.1, 0.25),
        (MARACAS, 0.03, 0.25),
        (COWBELL, 0.08, 0.15),
        (CYMBAL, 0.8, 0.1),
        (OPEN_HAT, 0.45, 0.1),
        (CLOSED_HAT, 0.05, 0.1),
    ];
    let skins = [0.2, 0.13, 0.1, 0.18, 0.1, 0.08];
    let skins = skins
        .iter()
        .enumerate()
        .map(|(i, long)| (TOMS + i, *long, 0.16));
    for (drum, long, near) in near.into_iter().chain(skins) {
        let window = if drum == BASS { 960 } else { 96 };
        let window = if (TOMS..RIM).contains(&drum) {
            480
        } else {
            window
        };
        let got = seconds(drum, window, &[]);
        assert!(
            (got / long - 1.0).abs() < near,
            "{}: {got}",
            KEYS[drum].label
        );
    }
    // The ends of the machine's three Decays.
    for (drum, window, long) in [
        (BASS, 960, 0.05),
        (BASS, 960, 0.8),
        (CYMBAL, 480, 0.35),
        (CYMBAL, 480, 1.2),
        (OPEN_HAT, 96, 0.09),
        (OPEN_HAT, 96, 0.6),
    ] {
        let got = seconds(drum, window, &[(DECAY, long)]);
        assert!(
            (got / long - 1.0).abs() < 0.21,
            "{} {long}: {got}",
            KEYS[drum].label
        );
    }
}

/// Plain and accented, every drum has the volts of the notes' table.
#[test]
fn each_is_as_loud_as_it_was_built() {
    for (drum, (plain, full)) in VOLTS.into_iter().enumerate() {
        let mut bench = machine();
        // Noise is not twice as loud alike, so those are heard over a few.
        for i in 0..8 {
            hit(&mut bench, drum, i * 48_000);
        }
        let mean = |bench: &Bench| {
            let sound = bench.play(8.0);
            sound.chunks(48_000).map(volts).sum::<f32>() / 8.0
        };
        let soft = mean(&bench);
        bench.press(ACCENT, 0, Edge::Down);
        let hard = mean(&bench);
        let name = KEYS[drum].label;
        assert!(
            (f64::from(soft) / plain - 1.0).abs() < 0.12,
            "{name}: {soft}"
        );
        assert!(
            (f64::from(hard) / full - 1.0).abs() < 0.15,
            "{name}: {hard}"
        );
        bench.set(AMOUNT, 0.0);
        assert_eq!(mean(&bench), soft, "an Accent of nothing");
    }
}

/// What is metal or noise is loudest where its filters are.
#[test]
fn each_is_as_bright_as_it_was_built() {
    for (drum, loudest) in [
        (CLAP, 1000.0),
        (MARACAS, 12_000.0),
        (CYMBAL, 8000.0),
        (OPEN_HAT, 8000.0),
        (CLOSED_HAT, 10_000.0),
    ] {
        let sound = one(drum, 0.2, &[]);
        let loud = octave(&sound, loudest);
        for hz in [125.0, 250.0, 500.0, 2000.0] {
            if hz * 2.0 <= loudest {
                let got = octave(&sound, hz);
                assert!(got < loud - 6.0, "{} {hz}: {got} {loud}", KEYS[drum].label);
            }
        }
    }
    // A closed hat is the brighter of the two.
    let tilt = |drum| {
        let sound = one(drum, 0.1, &[]);
        octave(&sound, 14_000.0) - octave(&sound, 7000.0)
    };
    assert!(tilt(CLOSED_HAT) > tilt(OPEN_HAT) + 3.0);
}

/// Tone and Snappy do what they say.
#[test]
fn tone_and_snappy() {
    let with = |drum: usize, key: &'static str, value: f64| {
        let mut bench = machine();
        bench.keep(key, value);
        hit(&mut bench, drum, 0);
        bench.play(0.2)
    };
    let click = |tone| octave(&with(BASS, "bassTone", tone)[..960], 4000.0);
    assert!(click(1.0) > click(0.0) + 6.0);
    let high = |tone| {
        let sound = with(SNARE, "snareTone", tone);
        octave(&sound, 476.0) - octave(&sound, 238.0)
    };
    assert!(high(1.0) > high(0.0) + 12.0);
    let noise = |snappy| octave(&with(SNARE, "snareSnappy", snappy), 6000.0);
    assert!(noise(1.0) > noise(0.0) + 30.0);
    let bright = |tone| {
        let sound = with(CYMBAL, "cymbalTone", tone);
        octave(&sound, 10_000.0) - octave(&sound, 3500.0)
    };
    assert!(
        bright(1.0) > bright(0.0) + 3.0,
        "{} {}",
        bright(0.0),
        bright(1.0)
    );
}

/// An octave of Tune, of Pitch or of both halves is an octave, and leaves how long a drum is.
#[test]
fn tuned_an_octave_up() {
    for (drum, hz) in [(BASS, 49.5), (TOMS + 2, 185.0), (COWBELL, 800.0)] {
        let from = if drum == COWBELL { 0 } else { 7200 };
        for (tune, all) in [(12.0, 0.0), (0.0, 12.0), (5.0, 7.0)] {
            let mut bench = machine();
            bench.keep(KEYS[drum].numbers[TUNE], tune);
            bench.set("pitch", all);
            hit(&mut bench, drum, 0);
            let got = pitch(&bench.play(0.6)[from..], hz * 1.4, hz * 2.8);
            assert!((got / hz / 2.0 - 1.0).abs() < 0.04, "{drum}: {got}");
        }
        let window = if drum == BASS { 960 } else { 480 };
        let (low, high) = (
            seconds(drum, window, &[]),
            seconds(drum, window, &[(TUNE, 12.0)]),
        );
        // What leaks into the bass drum has more to do with two capacitors half as large.
        let near = if drum == BASS { 0.35 } else { 0.15 };
        assert!((high / low - 1.0).abs() < near, "{drum}: {low} {high}");
    }
}

/// A hit lands on its sample, sounds, and is over: what is left is nothing at all.
#[test]
fn a_hit_lands_on_its_sample_and_ends() {
    for (drum, keys) in KEYS.iter().enumerate() {
        let mut bench = machine();
        hit(&mut bench, drum, 1237);
        let sound = bench.play(6.0);
        assert!(is_silent(&sound[..1237]));
        assert!(!is_silent(&sound[1237..1285]), "{}", keys.label);
        assert!(is_silent(&sound[200_000..]), "{}", keys.label);
    }
}

/// It is the same sound however it is asked for, with everything going at once.
#[test]
fn it_is_the_same_in_any_blocks() {
    let mut bench = machine();
    bench.set("drive", 0.4);
    for i in 0..48_i64 {
        hit(&mut bench, (i * 7) as usize % DRUMS, i * 997);
        let edge = if i % 3 == 0 { Edge::Down } else { Edge::Up };
        bench.press(ACCENT, i * 997, edge);
    }
    let whole = bench.play(1.5);
    for cut in [1, 37, 480] {
        assert_eq!(bench.play_by(1.5, cut).0, whole, "{cut} at a time");
    }
    assert!(whole.iter().all(|v| v.is_finite()));
}

/// The closed hat lets the open one out as the circuit does, whatever output either is on, and of two
/// at one sample it is the closed one.
#[test]
fn a_closed_hat_shuts_an_open_one() {
    let open = |shuts: Option<i64>| {
        let mut bench = machine();
        bench.option(KEYS[CLOSED_HAT].out, "b");
        bench.keep(KEYS[OPEN_HAT].numbers[DECAY], 2.0);
        hit(&mut bench, OPEN_HAT, 0);
        if let Some(at) = shuts {
            hit(&mut bench, CLOSED_HAT, at);
        }
        bench.play(0.5)
    };
    let (rings, shut) = (open(None), open(Some(4800)));
    assert_eq!(rings[..4800], shut[..4800]);
    // 43 ms to 1/e, so a tenth is 98.
    let left = |ms: usize| {
        let part = 4800 + ms * 48..4800 + (ms + 10) * 48;
        level(&shut[part.clone()]) / level(&rings[part])
    };
    assert!((0.05..0.2).contains(&left(98)), "{}", left(98));
    assert!(level(&open(Some(0))[4800..5280]) < 0.2 * level(&rings[4800..5280]));
}

/// Out takes a drum out of the mix, to that output alone.
#[test]
fn a_drum_on_an_output_of_its_own_is_not_in_the_mix() {
    let mut bench = machine();
    bench.option(KEYS[CLAVES].out, "a");
    hit(&mut bench, BASS, 0);
    hit(&mut bench, CLAVES, 0);
    let (mix, own) = (bench.play(0.5), bench.play_of("a", 0.5));
    assert!(peak(&own) > 0.2 && is_silent(&bench.play_of("b", 0.5)));
    assert!(power_at(&own, 2500.0) > 1e4 * power_at(&own, 50.0));
    assert!(power_at(&mix, 50.0) > 1e4 * power_at(&mix, 2500.0));
}

/// A list gives each drum its item, and Drive makes what is quiet louder and full no louder.
#[test]
fn a_list_is_an_item_a_drum() {
    let mut bench = machine();
    hit(&mut bench, SNARE, 0);
    let plain = peak(&bench.play(0.2));
    bench.list("level", &[1.0, 0.25]);
    let quiet = peak(&bench.play(0.2));
    assert!((quiet / plain - 0.25).abs() < 0.01, "{quiet} {plain}");
    bench.set("drive", 1.0);
    let driven = peak(&bench.play(0.2));
    assert!(driven > 2.0 * quiet && driven < 1.0, "{driven}");
}

/// A drum hit over and over goes on from where it is, and none of it leaps where a hit of its own does
/// not.
#[test]
fn a_roll_does_not_click() {
    let leap = |sound: &[f32]| {
        let leaps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        leaps.fold(0.0, f32::max)
    };
    for drum in [BASS, TOMS, TOMS + 4] {
        let mut bench = machine();
        hit(&mut bench, drum, 100);
        let alone = leap(&bench.play(0.5));
        for i in 1..16 {
            hit(&mut bench, drum, i * 3000);
        }
        let roll = leap(&bench.play(1.0));
        assert!(roll < alone * 1.2, "{drum}: {roll} {alone}");
    }
}

/// Every pattern has a name, is unlike the others and is known again, and a changed one is none of
/// them.
#[test]
fn the_patterns_are_known_by_their_cells() {
    for (i, (_, name)) in patterns::NAMES.iter().enumerate() {
        let value = patterns::value(i);
        assert_eq!(patterns::named(Some(&value)), Some(i), "{name}");
        assert!(mask(Some(&value), 1 + BASS) != 0 && mask(Some(&value), 0) != 0);
        let other = Value::grid(LANES, STEPS, |lane, step| {
            value.lit(lane, step) != ((lane, step) == (9, 15))
        });
        assert_eq!(patterns::named(Some(&other)), None);
    }
    assert_eq!(patterns::named(None), None);
}

/// It comes back at the least shift its lanes do, two steps at the least with Swing.
#[test]
fn it_comes_back_as_its_pattern_does() {
    let mut graph = crate::graph::Graph::new();
    let id = crate::nodes::add_to_graph(&mut graph, DEF.slug, emath::Pos2::ZERO).unwrap();
    let node = graph.get_mut(id).unwrap();
    assert_eq!(bars(node), 1.0, "a new one's");
    let floor = Value::grid(LANES, STEPS, |lane, step| lane == 1 && step % 4 == 0);
    node.values.insert(PATTERN, floor);
    assert_eq!(bars(node), 0.25);
    node.options.insert(PLAYS, "off".to_owned());
    assert_eq!(bars(node), 1.0 / 16.0);
    let swing = crate::graph::ControlValue::Float(60.0);
    node.controls.insert(SWING, swing);
    assert_eq!(bars(node), 0.125);
}

/// Every second step is as late as Swing says, before time 0 as after it.
#[test]
fn swing_moves_every_second_step() {
    for (step, straight, late) in [
        (0, 0.0, 0.0),
        (1, 1.0, 1.32),
        (2, 2.0, 2.0),
        (-1, -1.0, -0.68),
    ] {
        assert!((place(step, 0.5) - straight).abs() < 1e-12);
        assert!((place(step, 0.66) - late).abs() < 1e-12);
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later

use super::pitches::{EVEN, GEARED, OVER, hertz};
use super::{BARS, KEYS, TYPES, presets};
use crate::nodes::action::Edge;
use crate::nodes::sound::bench::{Bench, level, peak, power_at};

/// An organ with these drawbars out, all else plain, and Tone at 0.
fn organ(kind: &str, bars: [f64; BARS]) -> Bench {
    let mut bench = Bench::new("organ");
    bench.option("type", kind);
    for (key, out) in KEYS.iter().zip(bars) {
        bench.set(key, out);
    }
    bench.set("tone", 0.0);
    bench.set("level", 1.0);
    bench
}

const fn one(place: usize) -> [f64; BARS] {
    let mut bars = [0.0; BARS];
    bars[place] = 8.0;
    bars
}

/// These keys, each from a sample to another.
fn keys(bench: &mut Bench, keys: &[(i32, i64, i64)]) {
    let many = keys.len();
    let pitches: Vec<f64> = keys.iter().map(|(key, ..)| hertz(*key)).collect();
    bench.list("pitch", &pitches);
    let under = bench.under;
    for (i, (_, from, to)) in keys.iter().enumerate() {
        for (at, edge) in [(*from, Edge::Down), (*to, Edge::Up)] {
            bench.press_item((under, "gate"), (i as u8, many), at, edge);
        }
    }
}

const LONG: i64 = 1_000_000;

fn db(of: f64, to: f64) -> f64 {
    20.0 * (of / to).log10()
}

/// How much is at `hz`, as the height of a sine.
fn sine(sound: &[f32], hz: f64) -> f64 {
    power_at(sound, hz).sqrt() * 4.0
}

fn steepest(sound: &[f32]) -> f32 {
    let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
    steps.fold(0.0, f32::max)
}

/// How much is over `hz`, by two differences: what a click has and a note does not.
fn clicks(sound: &[f32]) -> f32 {
    let bends = sound
        .windows(4)
        .map(|w| (w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]).abs());
    bends.fold(0.0, f32::max)
}

/// **Each drawbar sounds where its pipe would**: on wheels within a cent of it, and on oscillators on it.
#[test]
fn a_drawbar_is_its_overtone() {
    for (kind, _) in TYPES {
        for (place, over) in OVER.into_iter().enumerate() {
            let mut bench = organ(kind, one(place));
            keys(&mut bench, &[(60, 0, LONG)]);
            let sound = bench.play(1.1);
            let sound = &sound[4800..];
            let want = hertz(60 + over);
            let around = (-30..=30).map(|i| want * 2f64.powf(f64::from(i) / 12_000.0));
            let best = around.max_by(|a, b| power_at(sound, *a).total_cmp(&power_at(sound, *b)));
            let cents = 1200.0 * (best.unwrap() / want).log2();
            let most = if *kind == "tonewheel" { 1.0 } else { 0.11 };
            assert!(cents.abs() <= most, "{kind} {place}: {cents}");
            if *kind == "tonewheel" {
                let shape = sine(sound, best.unwrap()) / 0.2;
                assert!((shape - 1.0).abs() < 0.02, "{place}: {shape}");
            }
        }
    }
}

/// 3 dB for each step, nothing at 0, and no jump between any two places.
#[test]
fn a_step_is_3_db() {
    let at = |out: f64| {
        let mut bars = [0.0; BARS];
        bars[2] = out;
        let mut bench = organ("tonewheel", bars);
        keys(&mut bench, &[(69, 0, LONG)]);
        level(&bench.play(0.6)[4800..])
    };
    let steps: Vec<f64> = (0..=8).map(|i| at(f64::from(i))).collect();
    assert_eq!(steps[0], 0.0);
    for pair in steps[1..].windows(2) {
        let step = db(pair[1], pair[0]);
        assert!((step - 3.01).abs() < 0.05, "{step}");
    }
    assert!((db(at(7.5), at(7.0)) - 1.505).abs() < 0.05);
    assert!(at(0.5) > 0.0 && at(0.5) < at(1.0));
    assert!(db(at(1.001), at(0.999)).abs() < 0.1);
}

/// The ends of the keyboard come back an octave nearer, and every wheel is one there is.
#[test]
fn the_ends_fold_back() {
    for key in 0..128 {
        for shafts in [&GEARED, &EVEN] {
            for (p, over) in shafts.of(key).into_iter().zip(OVER) {
                let (p, want) = (i32::from(p), key + over);
                assert_eq!((p - want) % 12, 0, "{key} {over}");
                let is_there = shafts.pitches[p as usize].hertz;
                assert!((32.0..8000.0).contains(&is_there) || p < 24, "{is_there}");
            }
        }
    }
    // The lowest key's 16 is its 8, and the highest key's 1 is three octaves down.
    let low = GEARED.of(36);
    assert_eq!((low[0], low[2]), (36, 36));
    assert_eq!(GEARED.of(48)[0], 36);
    assert_eq!(GEARED.of(96)[8], 108);
    // And in the sound: two drawbars on one wheel are one sine twice as high.
    let heard = |bars| {
        let mut bench = organ("tonewheel", bars);
        keys(&mut bench, &[(36, 0, LONG)]);
        sine(&bench.play(1.1)[4800..], GEARED.pitches[36].hertz)
    };
    let mut both = one(0);
    both[2] = 8.0;
    assert!((heard(both) / heard(one(0)) - 2.0).abs() < 0.02);
}

/// The 91 wheels run where published ones do.
#[test]
fn the_wheels_are_geared() {
    for (p, hertz) in [(24, 32.69), (69, 440.0), (107, 3_949.71), (114, 5_924.57)] {
        let is = GEARED.pitches[p].hertz;
        assert!((is - hertz).abs() < 0.01, "{p}: {is}");
    }
}

/// **The same pitch in two notes is one pitch.** A key and the one an octave under it share wheels, whenever
/// each was struck, so what they share adds up and never cancels.
#[test]
fn what_two_notes_share_is_in_phase() {
    for (kind, _) in TYPES {
        for later in [4_801, 5_003, 5_777] {
            let mut bars = one(2);
            bars[3] = 8.0;
            let mut bench = organ(kind, bars);
            keys(&mut bench, &[(72, 0, LONG), (60, later, LONG)]);
            let two = bench.play(1.2);
            let mut alone = organ(kind, bars);
            keys(&mut alone, &[(72, 0, LONG), (60, LONG, LONG)]);
            let one = alone.play(1.2);
            let hz = if *kind == "tonewheel" {
                GEARED.pitches[72].hertz
            } else {
                hertz(72)
            };
            let more = sine(&two[9600..], hz) / sine(&one[9600..], hz);
            assert!(more > 1.75, "{kind} {later}: {more}");
        }
    }
}

/// On the Tonewheel a chord of ten gives way by 2 to 4 dB. On the others it is all ten.
#[test]
fn a_chord_gives_way() {
    let chord: Vec<i32> = vec![48, 52, 55, 59, 62, 66, 69, 73, 76, 80];
    let heard = |kind, chord: &[i32]| {
        let mut bench = organ(kind, one(2));
        let all: Vec<_> = chord.iter().map(|key| (*key, 0, LONG)).collect();
        keys(&mut bench, &all);
        level(&bench.play(1.5)[9600..])
    };
    for (kind, least, most) in [("tonewheel", -4.5, -2.0), ("transistor", -0.3, 0.3)] {
        let gave = db(heard(kind, &chord), heard(kind, &chord[..1])) - 10.0;
        assert!((least..=most).contains(&gave), "{kind}: {gave}");
    }
}

/// **Percussion is struck once.** A key that comes down while another is held has none of its own, and one
/// that comes down after all are up has all of it.
#[test]
fn percussion_waits_for_every_key() {
    let hz = GEARED.pitches[60 + 19].hertz;
    let heard = |decay: &str, all: &[(i32, i64, i64)], at: usize| {
        let mut bench = organ("tonewheel", [0.0; BARS]);
        bench.option("percussion", "third");
        bench.option("decay", decay);
        keys(&mut bench, all);
        let sound = bench.play(4.0);
        sine(&sound[at..at + 2400], hz)
    };
    let first = heard("fast", &[(60, 0, LONG)], 480);
    assert!(first > 0.12, "{first}");
    // Half of a second in, 30 dB down, and no second strike by a key beside it.
    let gone = heard("fast", &[(60, 0, LONG)], 24_480);
    assert!((db(gone, first) + 30.0).abs() < 1.0, "{}", db(gone, first));
    let beside = [(48, 0, LONG), (60, 48_000, LONG)];
    assert!(db(heard("fast", &beside, 48_480), first) < -55.0);
    let after = [(48, 0, 47_000), (60, 48_000, LONG)];
    let again = heard("fast", &after, 48_480);
    assert!((again / first - 1.0).abs() < 0.03, "{again} {first}");
    // And slowly four times as long.
    let gone = heard("slow", &[(60, 0, LONG)], 96_480);
    assert!((db(gone, heard("slow", &[(60, 0, LONG)], 480)) + 30.0).abs() < 1.0);
    // It is the keys' signal, so it goes with them.
    let up = [(60, 0, 4800)];
    assert!(heard("slow", &up, 9600) < 1e-4);
}

/// Of a clean organ no key makes a sound of its own, down or up, and a worn one's does.
#[test]
fn a_key_clicks_as_much_as_tone_says() {
    let heard = |kind, tone| {
        let mut bench = organ(kind, one(2));
        bench.set("tone", tone);
        keys(&mut bench, &[(48, 4_803, 24_011)]);
        let sound = bench.play(1.0);
        let still = clicks(&sound[14_400..19_200]);
        (
            clicks(&sound[4_800..6_000]).max(clicks(&sound[24_000..26_000])),
            still,
        )
    };
    let (clean, still) = heard("tonewheel", 0.0);
    assert!(clean < 1e-3, "{clean} {still}");
    let (worn, _) = heard("tonewheel", 1.0);
    assert!(worn > 20.0 * clean, "{worn} {clean}");
}

/// Every choice is turned to every other under a chord, and every drawbar thrown: nothing jumps.
#[test]
fn an_edit_does_not_click() {
    use crate::audio::engine::{Io, Setup, Unit};
    use crate::graph::PortRef;
    use crate::nodes::cpu::NoAssets;
    let made = |options: &[(&str, &str)]| {
        let mut bench = organ("tonewheel", [0.0; BARS]);
        for (key, value) in options {
            bench.option(key, value);
        }
        let node = bench.graph.get(bench.under).unwrap();
        super::voice::Organ::new(&Setup::new(
            PortRef::new(bench.under, "sound"),
            node,
            &NoAssets,
        ))
    };
    let all: &[&[(&str, &str)]] = &[
        &[("type", "tonewheel")],
        &[("type", "tonewheel"), ("scanner", "c3")],
        &[("type", "tonewheel"), ("scanner", "v1")],
        &[
            ("type", "tonewheel"),
            ("scanner", "v3"),
            ("percussion", "second"),
            ("decay", "slow"),
        ],
        &[
            ("type", "transistor"),
            ("vibrato", "on"),
            ("percussion", "third"),
        ],
        &[("type", "combo"), ("vibrato", "on")],
        &[("type", "combo")],
    ];
    // Notes, pitch, gate, the nine, Tone, Level and Rate, a key held by hand.
    let mut wires = vec![0.0, hertz(60), 0.0];
    wires.extend([8.0, 8.0, 8.0, 6.0, 4.0, 5.0, 0.0, 3.0, 6.0]);
    wires.extend([0.3, 1.0, 6.0]);
    let organs: Vec<_> = all.iter().map(|options| made(options)).collect();
    let mut state = organs[0].start();
    Io::pressed(&wires, (2, Edge::Down), |io| organs[0].step(&mut state, io));
    let mut run = |organ: &super::voice::Organ, n: usize| -> Vec<f32> {
        let step = |_| Io::pressed(&wires, (2, None), |io| organ.step(&mut state, io)) as f32;
        (0..n).map(step).collect()
    };
    for from in &organs {
        for to in &organs {
            let was = run(from, 9600);
            let then = run(to, 9600);
            let around: Vec<f32> = was[9596..].iter().chain(&then[..1200]).copied().collect();
            let most = clicks(&was[4800..]).max(clicks(&then[4800..]));
            assert!(
                clicks(&around) < most * 1.6 + 2e-3,
                "{} {most}",
                clicks(&around)
            );
        }
    }
}

/// Notes at the top of the keyboard have nothing in them that is not theirs.
#[test]
fn the_top_does_not_alias() {
    for (kind, _) in TYPES {
        for key in [84, 95, 103] {
            let mut bench = organ(kind, [8.0; BARS]);
            bench.set("tone", if *kind == "tonewheel" { 0.0 } else { 1.0 });
            keys(&mut bench, &[(key, 0, LONG)]);
            let sound = bench.play(1.2);
            let sound = &sound[9600..];
            // All that belongs: each pitch and its overtones.
            let (shafts, many) = if *kind == "tonewheel" {
                (&GEARED, 1)
            } else {
                (&EVEN, 64)
            };
            let mut theirs: Vec<f64> = Vec::new();
            for p in shafts.of(key) {
                let hz = shafts.pitches[usize::from(p)].hertz;
                theirs.extend(
                    (1..=many)
                        .map(|n| hz * f64::from(n))
                        .filter(|hz| *hz < 24_000.0),
                );
            }
            let loudest = theirs.iter().map(|hz| sine(sound, *hz)).fold(0.0, f64::max);
            let mut stray = 0.0f64;
            for i in 1..1200 {
                let hz = f64::from(i) * 19.7;
                if theirs.iter().all(|own| (own - hz).abs() > 40.0) {
                    stray = stray.max(sine(sound, hz));
                }
            }
            assert!(
                db(stray, loudest) < -100.0,
                "{kind} {key}: {}",
                db(stray, loudest)
            );
        }
    }
}

/// The wheels lean their sound by as much as the line is long: V3 about 25 cents each way, 6.87 times a second,
/// and each setting further than the one before.
#[test]
fn the_scanner_bends() {
    let bends = |setting: &str| {
        let mut bench = organ("tonewheel", one(2));
        bench.option("scanner", setting);
        keys(&mut bench, &[(69, 0, LONG)]);
        let sound = bench.play(1.5);
        let ups: Vec<f64> = sound[9600..]
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0)
            .map(|(i, w)| i as f64 + f64::from(w[0] / (w[0] - w[1])))
            .collect();
        let pitches = ups.windows(5).map(|w| 4.0 * 48_000.0 / (w[4] - w[0]));
        let cents: Vec<f64> = pitches.map(|hz| 1200.0 * (hz / 440.0).log2()).collect();
        cents.iter().copied().fold(0.0, f64::max)
    };
    let [off, v1, v2, v3] = ["off", "v1", "v2", "v3"].map(bends);
    eprintln!("cents: {off} {v1} {v2} {v3}");
    assert!(off < 0.1, "{off}");
    assert!(v1 > 4.0 && v2 > v1 + 2.0 && v3 > v2 + 3.0, "{v1} {v2} {v3}");
    assert!((15.0..40.0).contains(&v3), "{v3}");
}

/// A bent note is where it is bent to, and is one with the others again once it comes back.
#[test]
fn a_note_bends_and_comes_back() {
    let mut bench = organ("transistor", one(2));
    let under = bench.under;
    bench.set("pitch", 440.0);
    bench.press("gate", 0, Edge::Down);
    bench.turn("pitch", 24_000, 440.0 * 2f64.powf(2.0 / 12.0));
    bench.turn("pitch", 72_000, 440.0);
    let sound = bench.play(3.0);
    let up = &sound[28_800..67_200];
    assert!(sine(up, hertz(71)) > 20.0 * sine(up, 440.0));
    let mut still = organ("transistor", one(2));
    still.set("pitch", 440.0);
    still.press("gate", 0, Edge::Down);
    assert_eq!(bench.under, under);
    let still = still.play(3.0);
    let off = sound[132_000..].iter().zip(&still[132_000..]);
    let off = off.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(off < 1e-5, "{off}");
    assert!(steepest(&sound) < 2.0 * steepest(&still));
}

/// Sixteen keys with all of it out, the worst it can be set to, and pitches far off the keys.
#[test]
fn it_stays_whole_at_the_ends() {
    for (kind, _) in TYPES {
        let mut bench = organ(kind, [8.0; BARS]);
        bench.set("tone", 1.0);
        bench.option("scanner", "c3");
        bench.option("vibrato", "on");
        bench.option("percussion", "second");
        let all: Vec<_> = (0..16)
            .map(|i| (i * 8, i64::from(i) * 100, 40_000))
            .collect();
        keys(&mut bench, &all);
        let sound = bench.play(1.5);
        assert!(peak(&sound) < 60.0, "{}", peak(&sound));
        assert_eq!(peak(&sound[48_000..]), 0.0, "{kind} rings on");
    }
    for hz in [0.0, 21.0, 19_999.0, 1e9] {
        let mut bench = organ("combo", [8.0; BARS]);
        bench.set("pitch", 440.0);
        bench.press("gate", 0, Edge::Down);
        bench.turn("pitch", 9600, hz);
        assert!(peak(&bench.play(1.0)) < 4.0);
    }
}

/// With nothing played there is nothing.
#[test]
fn it_is_silent_by_itself() {
    for (kind, _) in TYPES {
        let mut bench = organ(kind, [8.0; BARS]);
        bench.set("tone", 1.0);
        bench.option("scanner", "c3");
        assert_eq!(peak(&bench.play(0.5)), 0.0);
    }
}

/// Every preset is known again, and no two of them are far apart in how loud they are.
#[test]
fn a_preset_is_known_again() {
    for (place, (name, _)) in presets::NAMES.iter().enumerate() {
        let mut bench = Bench::new("organ");
        let all = presets::settings(place);
        for (key, value) in &all.options {
            bench.option(key, value);
        }
        for (key, value) in &all.controls {
            if *key == "rate" {
                bench.keep("rate", f64::from(*value));
            } else {
                bench.set(key, f64::from(*value));
            }
        }
        assert_eq!(
            presets::of(bench.graph.get(bench.under).unwrap()),
            Some(place)
        );
        keys(
            &mut bench,
            &[(48, 0, LONG), (64, 0, LONG), (67, 0, LONG), (72, 0, LONG)],
        );
        let sound = bench.play(1.0);
        let loud = 20.0 * level(&sound[9600..]).log10();
        eprintln!("{name}: {loud:.1} dB, peak {:.2}", peak(&sound));
        assert!((-27.0..-7.0).contains(&loud), "{name}: {loud}");
        assert!(peak(&sound) < 1.0, "{name}: {}", peak(&sound));
    }
}

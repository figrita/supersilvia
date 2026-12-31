// SPDX-License-Identifier: AGPL-3.0-or-later

use super::chip::{ROUND, Vibrato, bend};
use super::*;
use crate::audio::engine::SECOND;
use crate::nodes::action::Edge;
use crate::nodes::sound::bench::{Bench, level, peak, power_at};

/// A key held from the first sample, in a tone and a setting.
fn held(tone: &str, setting: &str, hertz: f64) -> Bench {
    let mut bench = Bench::new("cozytones");
    bench.option("tone", tone);
    bench.option("mod", setting);
    bench.set("pitch", hertz);
    bench.set("level", 1.0);
    bench.press("gate", 0, Edge::Down);
    bench
}

/// So many keys, each on its own item, all down from the first sample.
fn chord(bench: &mut Bench, pitches: &[f64]) {
    bench.list("pitch", pitches);
    for item in 0..pitches.len() {
        let to = (bench.under, "gate");
        bench.press_item(to, (item as u8, pitches.len()), 0, Edge::Down);
    }
}

fn part(sound: &[f32], from: f64, to: f64) -> &[f32] {
    &sound[(from * SECOND) as usize..(to * SECOND) as usize]
}

/// Every wave ends where it began, or it would walk off, and none goes past the chip's six bits. So
/// it does in every setting.
#[test]
fn every_wave_closes() {
    assert_eq!(tones::NAMES.len(), tones::TONES.len());
    for (t, (name, _)) in tones::NAMES.iter().enumerate() {
        for of in tones::TONES[t].waves.iter().flatten() {
            assert!([0, 1, 2, 4, 8].contains(&of.abs()), "{name} {of}");
        }
        for (m, (setting, _)) in tones::MODS.iter().enumerate() {
            let all = waves(t, m);
            assert_eq!(all[63], [0.0; 2], "{name} {setting}");
            assert!(all.iter().flatten().any(|v| *v != 0.0));
        }
    }
}

/// All eighty of them sound, in tune (some an octave up, as a Flute did), as loud as a sound should be, and a new one is a Piano.
#[test]
fn every_tone_sounds_in_tune() {
    for (tone, _) in tones::NAMES {
        for (setting, _) in tones::MODS {
            let sound = held(tone, setting, 220.0).play(1.2);
            let top = peak(&sound);
            assert!((0.05..1.2).contains(&top), "{tone} {setting}: {top}");
            // It repeats after four turns, so what there is of it is on a quarter of its pitch.
            let sound = part(&sound, 0.1, 1.1);
            let on: f64 = (1..40).map(|h| power_at(sound, 55.0 * f64::from(h))).sum();
            let off: f64 = (1..40)
                .map(|h| power_at(sound, 55.0 * (f64::from(h) + 0.5)))
                .sum();
            assert!(on > 30.0 * off, "{tone} {setting}: {on} {off}");
        }
    }
    let node = Bench::new("cozytones");
    let node = node.graph.get(node.under).unwrap();
    assert_eq!(node.option("tone"), "piano");
}

/// What the chip gives over half the samples a second is not folded back: a high note has nothing
/// between its harmonics.
#[test]
fn a_high_note_is_clean() {
    let sound = held("oboe", "none", 2500.0).play(0.6);
    let sound = part(&sound, 0.2, 0.6);
    let loudest = (1..36)
        .map(|h| power_at(sound, 625.0 * f64::from(h)))
        .fold(0.0, f64::max);
    for i in 1..70 {
        let hertz = 625.0 * f64::from(i) * 0.5 + 137.0;
        let there = power_at(sound, hertz);
        assert!(there < loudest * 1e-6, "{hertz}: {}", there / loudest);
    }
}

/// The parts of the envelope are as long as the chip's: Pipe Organ II takes 1.69 s to come up, and a
/// key that is let go of is out in 26 ms, or in 0.85 s with Sustain.
#[test]
fn it_comes_and_goes_in_the_chips_times() {
    let shape = drawn((9, 2), 400, 0.01, 10.0);
    let up = shape.iter().position(|w| w[0] >= 0.999).unwrap();
    assert!((167..=171).contains(&up), "{up}");

    for (release, silent, still) in [
        // What is left past the 26 ms is the output's, which lets nothing under 30 Hz by.
        ("off", 0.15, 0.0),
        ("sustain", 0.9, 0.6),
        ("reverb", 1.8, 1.2),
        ("both", 2.6, 1.9),
    ] {
        let mut bench = held("organ", "none", 440.0);
        bench.option("release", release);
        bench.press("gate", 24_000, Edge::Up);
        let sound = bench.play(3.4);
        if release == "off" {
            let (was, now) = (part(&sound, 0.4, 0.5), part(&sound, 0.53, 0.6));
            let (was, now) = (power_at(was, 440.0), power_at(now, 440.0));
            assert!(now < 1e-4 * was, "{was} {now}");
        }
        let after = part(&sound, 0.5 + silent, 3.4);
        assert!(peak(after) < 2e-3, "{release} {}", peak(after));
        if still > 0.0 {
            let ring = peak(part(&sound, 0.5 + still, 0.6 + still));
            assert!(ring > 1e-3, "{release} {ring}");
        }
    }
}

/// A note's last part halves its speed under an eighth, and Reverb's is slower still.
#[test]
fn the_last_of_a_note_slows_down() {
    // A of a Piano, 0.4 s or more after it has gone under a half.
    let all = drawn((0, 0), 3000, 0.001, 10.0);
    let when = |loud: f32| all.iter().position(|w| w[0] < loud).unwrap() as f32 / 1000.0;
    let (early, late) = (when(0.2) - when(0.4), when(0.02) - when(0.12));
    assert!(
        (early - 0.2 * 255.0 * 32_768.0 / 4.0 / 618_358.0).abs() < 0.01,
        "{early}"
    );
    assert!(
        (late - 0.1 * 255.0 * 32_768.0 / 2.0 / 618_358.0).abs() < 0.02,
        "{late}"
    );
}

/// The further a strike of a Mandolin has fallen, the longer the next one holds: they are one long
/// and one short at first, and even out.
#[test]
fn a_strike_goes_on_from_where_the_last_one_was() {
    let all = drawn((4, 0), 1000, 0.001, 10.0);
    let least = |n: usize| {
        let from = (n as f32 * 79.49) as usize;
        all[from + 20..from + 79]
            .iter()
            .map(|w| w[0])
            .fold(1.0, f32::min)
    };
    let falls: Vec<f32> = (0..10).map(least).collect();
    // As two keyboards have them: 0.69, 0.25, 0.53, 0.35 and so on.
    for (n, want) in [(0, 0.69), (1, 0.25), (2, 0.53), (3, 0.35)] {
        assert!((falls[n] - want).abs() < 0.06, "{falls:?}");
    }
    assert!((falls[8] - falls[9]).abs() < 0.05, "{falls:?}");
}

/// A Mandolin is struck 12.6 times a second for as long as it is held. In I about half of the strikes
/// are not heard: A is still coming in, and there is no first part for it to begin again with.
#[test]
fn a_mandolin_strikes_again() {
    let strikes = |setting: usize| {
        let all = drawn((4, setting), 3000, 0.001, 10.0);
        // A is at its loudest once in each strike.
        let falls = all.windows(2).filter(|w| w[0][0] >= 0.98 && w[1][0] < 0.98);
        falls.count()
    };
    let (one, fewer) = (strikes(0), strikes(1));
    assert!((36..=39).contains(&one), "{one}");
    assert!((18..=24).contains(&fewer), "{fewer}");
}

/// The vibrato goes both ways of the note, by the more where it is Wide, and Late waits.
#[test]
fn it_wavers() {
    let strays = |vibrato: &str, from: f64, to: f64| {
        let mut bench = held("organ", "none", 1000.0);
        bench.option("vibrato", vibrato);
        let sound = bench.play(1.6);
        let sound = part(&sound, from, to);
        // How much of it is not at its own pitch.
        1.0 - power_at(sound, 1000.0) / (level(sound).powi(2) / 8.0)
    };
    let off = strays("off", 0.9, 1.5);
    let (narrow, wide) = (strays("narrow", 0.9, 1.5), strays("wide", 0.9, 1.5));
    assert!(narrow > off + 0.05, "{off} {narrow}");
    assert!(wide > narrow + 0.1, "{narrow} {wide}");
    let late = strays("delayed", 0.9, 1.5);
    assert!((late - wide).abs() < 0.01, "{wide} {late}");
}

/// How far it goes is what the patent's circuit comes to, in cents, with its jump from F to F sharp, in
/// every octave. It begins at the note and goes up first.
#[test]
fn a_vibrato_is_as_deep_as_the_circuit_has_it() {
    let furthest = |vibrato, age: f64, hertz: f64| {
        let all = (0..ROUND).map(|count| bend((vibrato, 0), count, age, hertz));
        let cents = all.map(|by| 1200.0 * by.log2());
        cents.fold([0.0f64; 2], |[up, down], c| [up.max(c), down.min(c)])
    };
    for (key, wide, narrow) in [
        (60, 15.5, 3.9),
        (64, 12.3, 3.1),
        (65, 11.6, 2.9),
        (66, 19.2, 8.2),
        (69, 16.2, 6.9),
        (71, 14.5, 6.2),
    ] {
        for octave in [-24, 0, 24] {
            let hertz = 440.0 * (f64::from(key + octave - 69) / 12.0).exp2();
            for (vibrato, want) in [(Vibrato::Wide, wide), (Vibrato::Narrow, narrow)] {
                let [up, down] = furthest(vibrato, 0.0, hertz);
                assert!((up - want).abs() < 0.2, "{key} {vibrato:?}: {up}");
                assert!((down + want).abs() < 0.2, "{key} {vibrato:?}: {down}");
            }
        }
    }
    assert_eq!(furthest(Vibrato::Off, 1e6, 440.0), [0.0; 2]);
    // Late comes in on each note by itself, and is Wide once it is there.
    let late = |seconds: f64| furthest(Vibrato::Late, seconds * SECOND, 440.0)[0];
    assert_eq!(late(0.0), 0.0);
    assert!((4.0..12.0).contains(&late(0.2)), "{}", late(0.2));
    assert_eq!(late(0.5), furthest(Vibrato::Wide, 0.0, 440.0)[0]);
    assert!(bend((Vibrato::Wide, 0), 0, 0.0, 440.0) > 1.0);
}

/// Each Depth is twice the one before, to the bit, and none goes through 0. A Rate is how far the counter
/// goes on a tick.
#[test]
fn rate_and_depth_are_bits() {
    let far = |depth: u32| bend((Vibrato::Wide, depth), 30, 0.0, 440.0) - 1.0;
    for depth in 1..=6 {
        assert!((far(depth) - 2.0 * far(depth - 1)).abs() < 1e-12);
    }
    for count in 0..ROUND {
        for key in 0..12 {
            let hertz = 440.0 * (f64::from(key) / 12.0).exp2();
            let to = bend((Vibrato::Wide, 6), count, 0.0, hertz);
            assert!((0.2..1.9).contains(&to), "{key} {count} {to}");
        }
    }
    for rate in [4.0, 8.0, 16.0] {
        let mut bench = held("accordion", "none", 1000.0);
        bench.option("vibrato", "wide");
        bench.keep("rate", rate);
        let sound = bench.play(1.2);
        let sound = part(&sound, 0.2, 1.2);
        // A sideband is as far off the note as the vibrato is quick.
        let hertz = 6.29 * rate / 4.0;
        let on = power_at(sound, 1000.0 + hertz);
        let off = power_at(sound, 1000.0 + hertz * 1.5);
        assert!(on > 10.0 * off, "{rate}: {on} {off}");
    }
}

/// A key that is only touched still sounds: what was coming in is there within 53 ms, and goes from there.
#[test]
fn a_short_note_is_all_there_first() {
    // One takes 1.7 seconds to come in, and the other a sixth of one.
    for (tone, setting) in [("pipeOrgan", "two"), ("horn", "none")] {
        let bench = held(tone, setting, 440.0);
        let long = level(part(&bench.play(3.0), 2.5, 2.9));
        let mut bench = held(tone, setting, 440.0);
        bench.press("gate", 480, Edge::Up);
        let sound = bench.play(0.5);
        let most = (0..20).map(|i| {
            level(part(
                &sound,
                f64::from(i) * 0.005,
                f64::from(i) * 0.005 + 0.01,
            ))
        });
        let most = most.fold(0.0, |a, b| if b > a { b } else { a });
        assert!(most > 0.7 * long, "{tone}: {most} {long}");
        assert!(peak(part(&sound, 0.25, 0.5)) < 0.01, "{tone}");
    }
}

/// Every key is a voice of its own, down one cable, and one sound leaves it.
#[test]
fn a_chord_is_one_sound() {
    let pitches = [220.0, 277.18, 329.63];
    let mut bench = held("accordion", "none", 220.0);
    bench = {
        let mut fresh = Bench::new("cozytones");
        fresh.option("tone", "accordion");
        fresh.set("level", 1.0);
        chord(&mut fresh, &pitches);
        let one = part(&bench.play(1.0), 0.3, 1.0).to_vec();
        let all = fresh.play(1.0);
        let all = part(&all, 0.3, 1.0);
        for pitch in pitches {
            assert!(power_at(all, pitch) > 20.0 * power_at(all, pitch * 1.06));
        }
        assert!(level(all) > 1.3 * level(&one));
        assert_eq!(fresh.voices(fresh.under), 1);
        fresh
    };
    // One of them is let go of, and the others go on.
    let to = (bench.under, "gate");
    bench.press_item(to, (1, 3), 24_000, Edge::Up);
    let sound = bench.play(1.5);
    let after = part(&sound, 0.7, 1.4);
    assert!(power_at(after, 220.0) > 1e-4);
    assert!(power_at(after, 277.18) < power_at(after, 220.0) * 1e-3);
}

/// In Mono the last key down is heard, and the one before it that is held is gone back to.
#[test]
fn mono_goes_back() {
    let mut bench = Bench::new("cozytones");
    bench.option("tone", "clarinet");
    bench.option("mono", "on");
    bench.set("level", 1.0);
    bench.list("pitch", &[220.0, 330.0]);
    let to = (bench.under, "gate");
    bench.press_item(to, (0, 2), 0, Edge::Down);
    bench.press_item(to, (1, 2), 24_000, Edge::Down);
    bench.press_item(to, (1, 2), 48_000, Edge::Up);
    bench.press_item(to, (0, 2), 72_000, Edge::Up);
    let sound = bench.play(2.0);
    for (from, is, not) in [
        (0.1, 220.0, 330.0),
        (0.6, 330.0, 220.0),
        (1.1, 220.0, 330.0),
    ] {
        let now = part(&sound, from, from + 0.35);
        let (is, not) = (power_at(now, is), power_at(now, not));
        assert!(is > 1e-4 && is > 1e3 * not, "{from}: {is} {not}");
    }
    assert!(peak(part(&sound, 1.6, 2.0)) < 1e-3);
}

/// A flat battery sags as an amplifier does: a chord comes out and gives way, a note held under a loud
/// one ducks and swells back, and the pitch stays where it is.
#[test]
fn a_flat_battery_sags_and_holds_its_pitch() {
    let play = |battery: f64, stab: bool| {
        let mut bench = Bench::new("cozytones");
        bench.option("tone", "organ");
        bench.set("level", 1.0);
        bench.keep("battery", battery);
        // None of the others has a harmonic where the held one is.
        let pitches = [880.0, 131.0, 165.0, 205.0, 240.0, 311.0];
        bench.list("pitch", &pitches);
        let to = (bench.under, "gate");
        bench.press_item(to, (0, pitches.len()), 0, Edge::Down);
        for item in (1..pitches.len()).filter(|_| stab) {
            let of = (item as u8, pitches.len());
            bench.press_item(to, of, SECOND as i64, Edge::Down);
            bench.press_item(to, of, 2 * SECOND as i64, Edge::Up);
        }
        bench.play(4.0)
    };
    let high = |sound: &[f32], from: f64| power_at(part(sound, from, from + 0.25), 880.0).sqrt();
    let (new, flat) = (play(0.0, true), play(1.0, true));
    let ducks = high(&flat, 1.5) / high(&flat, 0.7);
    assert!(ducks < 0.6 * high(&new, 1.5) / high(&new, 0.7), "{ducks}");
    let back = high(&flat, 3.7) / high(&flat, 0.7);
    assert!((0.95..1.05).contains(&back), "{back}");
    let soon = high(&flat, 2.05) / high(&flat, 0.7);
    assert!(ducks < soon && soon < 0.98 * back, "{ducks} {soon} {back}");

    // The most of it is on the same cent, under a chord and alone.
    for (stab, from) in [(false, 1.0), (true, 1.1)] {
        let cents = |sound: &[f32]| {
            let sound = part(sound, from, from + 0.8);
            let loud = |c: &i32| power_at(sound, 880.0 * (f64::from(*c) / 1200.0).exp2());
            (-60..60)
                .max_by(|a, b| loud(a).total_cmp(&loud(b)))
                .unwrap()
        };
        let (is, want) = (cents(&play(1.0, stab)), cents(&play(0.0, stab)));
        assert!((is - want).abs() <= 1, "{is} and not {want} cents");
    }
}

/// Each fault is nothing at 0 and more the further it is turned: a speaker tears, and a board hums with
/// no key down.
#[test]
fn it_is_old() {
    let torn = |speaker: f64| {
        let mut bench = held("organ", "none", 440.0);
        bench.keep("speaker", speaker);
        let sound = bench.play(0.8);
        let sound = part(&sound, 0.3, 0.8);
        let high: f64 = (4..14).map(|h| power_at(sound, 440.0 * f64::from(h))).sum();
        high / power_at(sound, 440.0)
    };
    assert!(torn(1.0) > 2.0 * torn(0.0), "{} {}", torn(1.0), torn(0.0));

    let quiet = |dirt: f64| {
        let mut bench = Bench::new("cozytones");
        bench.set("level", 1.0);
        bench.keep("crosstalk", dirt);
        level(&bench.play(1.0))
    };
    assert_eq!(quiet(0.0), 0.0);
    assert!(quiet(0.3) > 1e-4 && quiet(1.0) > 5.0 * quiet(0.3));
}

/// With everything turned all the way up and sixteen keys down it still is a sound, and the same one
/// however it is cut.
#[test]
fn it_holds_at_its_worst() {
    let mut bench = Bench::new("cozytones");
    bench.option("tone", "horn");
    bench.option("vibrato", "wide");
    bench.option("release", "both");
    bench.set("level", 1.0);
    for key in ["battery", "speaker", "crosstalk", "touch"] {
        bench.keep(key, 1.0);
    }
    let pitches: Vec<f64> = (0..16).map(|i| 60.0 * f64::from(i + 1)).collect();
    chord(&mut bench, &pitches);
    let sound = bench.play(1.0);
    assert!((0.05..4.0).contains(&peak(&sound)), "{}", peak(&sound));
    assert_eq!(bench.play_by(1.0, 77).0, sound);
}

/// Touch at 0 is the keyboard's own: every key is as loud, however it is struck.
#[test]
fn touch_is_how_hard_a_key_is_struck() {
    let loud = |touch: f64, velocity: f64| {
        let mut bench = held("organ", "none", 330.0);
        bench.keep("touch", touch);
        bench.set("velocity", velocity);
        level(&bench.play(0.5))
    };
    assert_eq!(loud(0.0, 0.1), loud(0.0, 1.0));
    assert!(loud(1.0, 0.3) < 0.2 * loud(1.0, 1.0));
}

/// Written to the directory named by `COZY_OUT`, to be listened to.
#[test]
#[ignore = "writes files"]
fn out() {
    let to = std::path::PathBuf::from(std::env::var("COZY_OUT").unwrap());
    for (tone, _) in tones::NAMES {
        for (setting, _) in tones::MODS {
            let sound = held(tone, setting, 261.625_565).play(3.0);
            let bytes: Vec<u8> = sound.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(to.join(format!("{tone}_{setting}.f32")), bytes).unwrap();
        }
    }
}

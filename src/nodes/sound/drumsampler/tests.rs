// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::nodes::sound::bench::{Bench, level, peak, power_at};

fn note(hz: f32, seconds: f32) -> Vec<f32> {
    (0..(48_000.0 * seconds) as usize)
        .map(|i| (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin() * 0.5)
        .collect()
}

/// A kit at full with these sounds on its first pads.
fn kit(sounds: &[Vec<f32>]) -> Bench {
    let mut bench = Bench::new("drumsampler");
    bench.set("level", 1.0);
    for (keys, sound) in KEYS.iter().zip(sounds) {
        bench.file_on(keys.file, Samples::of(sound.clone()));
    }
    bench
}

fn hit(bench: &mut Bench, pad: usize, at: i64) {
    bench.press(KEYS[pad - 1].play, at, Edge::Down);
}

fn number(bench: &mut Bench, pad: usize, number: usize, value: f64) {
    bench.keep(KEYS[pad - 1].numbers[number], value);
}

fn leap(sound: &[f32]) -> f32 {
    let leaps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
    leaps.fold(0.0, f32::max)
}

fn is_silent(sound: &[f32]) -> bool {
    sound.iter().all(|v| *v == 0.0)
}

/// The names stand for what the definition has in the same places.
#[test]
fn every_pads_names_are_its_own() {
    for (i, keys) in KEYS.iter().enumerate() {
        assert_eq!(DEF.inputs[i].key, keys.play);
        for (n, key) in keys.numbers.iter().enumerate() {
            assert_eq!(DEF.hidden[i * NUMBERS + n].key, *key);
        }
        for key in [keys.file, keys.mode, keys.filter, keys.choke, keys.out] {
            assert!(DEF.option(key).is_some_and(|o| o.in_region), "{key}");
        }
    }
    assert_eq!(DEF.hidden.len(), PADS * NUMBERS);
}

/// A hit lands on its sample, and a pad nobody has touched is its file to the sample, on both sides.
#[test]
fn a_hit_lands_on_its_sample() {
    let file = note(440.0, 0.5);
    let mut bench = kit(std::slice::from_ref(&file));
    hit(&mut bench, 1, 1237);
    for side in ["left", "right"] {
        let sound = bench.play_of(side, 1.0);
        assert!(is_silent(&sound[..1237]));
        assert_eq!(sound[1237..1237 + 24_000], file);
        assert!(is_silent(&sound[1237 + 24_000..]));
    }
    assert!(is_silent(&bench.play_of("a", 1.0)));
}

/// Two hits are alike to the bit wherever they fall.
#[test]
fn every_hit_is_alike() {
    let mut bench = kit(&[note(300.0, 0.2)]);
    bench.option(KEYS[0].filter, "lowpass");
    for (n, value) in [(BEND, 24.0), (SWEEP, 4.0), (DRIVE, 0.5), (SUSTAIN, 0.0)] {
        number(&mut bench, 1, n, value);
    }
    hit(&mut bench, 1, 100);
    hit(&mut bench, 1, 20_013);
    let sound = bench.play(1.0);
    assert_eq!(sound[100..10_000], sound[20_013..29_913]);
}

/// A pad hit again while it sounds starts again without a click.
#[test]
fn a_pad_starts_again_without_a_click() {
    let mut bench = kit(&[note(440.0, 1.0)]);
    for i in 0..20 {
        hit(&mut bench, 1, 100 + i * 1111);
    }
    let sound = bench.play(1.0);
    assert!(leap(&sound) < 0.07, "{}", leap(&sound));
    assert!(peak(&sound) < 1.0);
}

/// Pads of one Choke cut one another in 2 ms without a click, on whatever output they are, and no
/// other pad.
#[test]
fn a_choke_cuts_what_sounds() {
    let mut bench = kit(&[note(100.0, 1.0), note(3000.0, 0.01), note(100.0, 1.0)]);
    for (pad, choke) in [(1, "1"), (2, "1"), (3, "2")] {
        bench.option(KEYS[pad - 1].choke, choke);
    }
    bench.option(KEYS[1].out, "b");
    bench.option(KEYS[2].out, "c");
    hit(&mut bench, 1, 0);
    hit(&mut bench, 3, 0);
    hit(&mut bench, 2, 9_900);
    let open = bench.play(1.0);
    assert!(peak(&open[9000..9900]) > 0.4);
    assert!(is_silent(&open[10_000..]));
    assert!(leap(&open) < 0.02, "{}", leap(&open));
    assert!(peak(&bench.play_of("b", 1.0)[9_900..]) > 0.3);
    assert!(peak(&bench.play_of("c", 1.0)[20_000..40_000]) > 0.4);
}

/// Out takes a pad out of the mix, to that output alone.
#[test]
fn a_pad_on_an_output_of_its_own_is_not_in_the_mix() {
    let mut bench = kit(&[note(300.0, 0.5), note(1100.0, 0.5)]);
    bench.option(KEYS[1].out, "a");
    hit(&mut bench, 1, 0);
    hit(&mut bench, 2, 0);
    let (mix, own) = (bench.play(0.5), bench.play_of("a", 0.5));
    assert!(power_at(&mix, 300.0) > 1e6 * power_at(&mix, 1100.0));
    assert!(power_at(&own, 1100.0) > 1e6 * power_at(&own, 300.0));
}

/// Pan turns one side down and leaves the other as it was.
#[test]
fn pan_is_between_the_sides() {
    let mut bench = kit(&[note(300.0, 0.5)]);
    number(&mut bench, 1, PAN, 0.5);
    hit(&mut bench, 1, 0);
    let (left, right) = (bench.play_of("left", 0.4), bench.play_of("right", 0.4));
    assert!((level(&left) / level(&right) - 0.5).abs() < 1e-3);
    assert!((peak(&right) - 0.5).abs() < 1e-3);
}

/// Attack, Decay and Sustain take the times they say, and a pad that is a Gate goes out over Release
/// where a One Shot plays on.
#[test]
fn the_envelope_takes_the_times_it_says() {
    let mut bench = kit(&[vec![1.0; 48_000]]);
    for (n, value) in [(ATTACK, 0.1), (DECAY, 0.1), (SUSTAIN, 0.5), (RELEASE, 0.1)] {
        number(&mut bench, 1, n, value);
    }
    hit(&mut bench, 1, 0);
    bench.press(KEYS[0].play, 24_000, Edge::Up);
    let sound = bench.play(0.9);
    assert!((sound[2400] - 0.5).abs() < 0.01, "{}", sound[2400]);
    assert!((sound[4800] - 1.0).abs() < 0.01, "{}", sound[4800]);
    assert!((sound[9700] - 0.5).abs() < 0.01, "{}", sound[9700]);
    assert!((sound[40_000] - 0.5).abs() < 0.001, "a One Shot plays on");
    bench.option(KEYS[0].mode, "gate");
    let sound = bench.play(0.9);
    assert!((sound[23_000] - 0.5).abs() < 0.001);
    assert!(sound[28_800] < 0.01 && is_silent(&sound[36_000..]));
    assert!(leap(&sound) < 0.01);
}

/// Pitch, the kit's Pitch and Bend add up, and Bend is gone after its time.
#[test]
fn pitches_add_up() {
    let heard = |pitch: f64, kit_pitch: f64, bend: f64| {
        let mut bench = kit(&[note(300.0, 2.0)]);
        number(&mut bench, 1, PITCH, pitch);
        number(&mut bench, 1, BEND, bend);
        number(&mut bench, 1, BEND_TIME, 0.05);
        bench.set("pitch", kit_pitch);
        hit(&mut bench, 1, 0);
        bench.play(0.8)
    };
    let both = heard(5.0, 7.0, 0.0);
    assert!(power_at(&both[4800..], 600.0) > 1e5 * power_at(&both[4800..], 300.0));
    let bent = heard(0.0, 0.0, 24.0);
    assert!(power_at(&bent[9600..], 300.0) > 1e4 * power_at(&bent[9600..], 330.0));
    let up = bent[..480]
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    assert!(up >= 6, "two octaves up at first: {up}");
}

/// The filter leaves what it says it does, and Sweep opens it at the hit and lets it close.
#[test]
fn the_filter_opens_and_closes() {
    let through = |mode: &str, hz: f32| {
        let mut bench = kit(&[note(hz, 1.0)]);
        bench.option(KEYS[0].filter, mode);
        hit(&mut bench, 1, 0);
        20.0 * (level(&bench.play(0.9)[4800..]) / (0.5 / 2f64.sqrt())).log10()
    };
    for (mode, low, at, high) in [
        ("lowpass", 0.0, -3.0, -24.0),
        ("highpass", -24.0, -3.0, 0.0),
        ("bandpass", -9.5, 0.0, -9.5),
    ] {
        for (hz, wanted) in [(250.0, low), (1000.0, at), (4000.0, high)] {
            let got = through(mode, hz);
            assert!((got - wanted).abs() < 1.6, "{mode} at {hz}: {got}");
        }
    }
    let mut bench = kit(&[note(4000.0, 1.0)]);
    bench.option(KEYS[0].filter, "lowpass");
    number(&mut bench, 1, SWEEP, 4.0);
    hit(&mut bench, 1, 0);
    let sound = bench.play(0.9);
    assert!(level(&sound[..480]) > 0.3, "open: {}", level(&sound[..480]));
    assert!(level(&sound[20_000..]) < 0.03);
}

/// A filter that rings where the file ends dies away.
#[test]
fn a_filter_rings_past_the_end_of_the_file() {
    for mode in ["lowpass", "highpass", "bandpass"] {
        let mut bench = kit(&[note(100.0, 0.1)]);
        bench.option(KEYS[0].filter, mode);
        number(&mut bench, 1, CUTOFF, 100.0);
        number(&mut bench, 1, RESONANCE, 10.0);
        hit(&mut bench, 1, 0);
        let sound = bench.play(2.0);
        let after = &sound[4790..];
        // It rings at up to 5, which moves by 0.065 in a sample.
        assert!(leap(after) < 0.1, "{mode}: {}", leap(after));
        assert!(peak(&after[400..]) > 0.1 && is_silent(&after[80_000..]));
    }
}

/// Drive is nothing at 0, and makes what is quiet louder and full no louder than full.
#[test]
fn drive_is_never_over_full() {
    let driven = |drive: f64, loud: f32| {
        let mut bench = kit(&[note(200.0, 0.5).iter().map(|v| v * loud * 2.0).collect()]);
        number(&mut bench, 1, DRIVE, drive);
        hit(&mut bench, 1, 0);
        peak(&bench.play(0.4))
    };
    assert!((driven(0.0, 0.1) - 0.1).abs() < 1e-3);
    assert!(driven(1.0, 0.1) > 0.7);
    assert!((driven(1.0, 1.0) - 1.0).abs() < 1e-3);
}

/// A list gives each pad its item, and a pad past its end what the knob starts at.
#[test]
fn a_list_is_an_item_a_pad() {
    let mut bench = kit(&[note(300.0, 0.5), note(900.0, 0.5), note(2100.0, 0.5)]);
    for pad in 1..=3 {
        hit(&mut bench, pad, 0);
    }
    bench.list("level", &[1.0, 0.25]);
    bench.list("pitch", &[0.0, 12.0]);
    let sound = bench.play(0.2);
    let at = |hz| power_at(&sound, hz).sqrt() * 4.0;
    assert!((at(300.0) - 0.5).abs() < 0.02, "{}", at(300.0));
    assert!((at(1800.0) - 0.125).abs() < 0.02, "{}", at(1800.0));
    assert!((at(2100.0) - 0.25).abs() < 0.02, "{}", at(2100.0));
}

/// The kit's Decay is over each pad's own.
#[test]
fn the_kits_decay_is_every_pads() {
    let long = |by: f64| {
        let mut bench = kit(&[vec![1.0; 48_000]]);
        number(&mut bench, 1, SUSTAIN, 0.0);
        number(&mut bench, 1, DECAY, 0.4);
        bench.set("decay", by);
        hit(&mut bench, 1, 0);
        let sound = bench.play(1.0);
        sound.iter().position(|v| *v < 0.01).unwrap()
    };
    assert!(
        (long(1.0) as f64 / 19_200.0 - 0.92).abs() < 0.03,
        "{}",
        long(1.0)
    );
    assert!((long(0.5) as f64 * 2.0 / long(1.0) as f64 - 1.0).abs() < 0.02);
}

/// Start and End are the part that plays, with no click at either.
#[test]
fn it_plays_from_start_to_end() {
    let mut bench = kit(&[vec![0.5; 48_000]]);
    number(&mut bench, 1, START, 0.25);
    number(&mut bench, 1, END, 0.5);
    hit(&mut bench, 1, 0);
    let sound = bench.play(1.0);
    assert_eq!(sound[6000], 0.5);
    assert!(sound[11_990] > 0.49 && is_silent(&sound[12_110..]));
    assert!(leap(&sound) < 0.01, "{}", leap(&sound));
}

/// A pad with no file is silent and still chokes, which is how to stop a sound by hand.
#[test]
fn an_empty_pad_chokes() {
    let mut bench = kit(&[note(100.0, 1.0)]);
    bench.option(KEYS[0].choke, "3");
    bench.option(KEYS[5].choke, "3");
    hit(&mut bench, 1, 0);
    hit(&mut bench, 6, 9000);
    assert!(is_silent(&bench.play(1.0)[9100..]));
}

/// The starting kit is small, and every one of its sounds is a short WAV of its own.
#[test]
fn the_starting_kit_is_small() {
    let mut names: Vec<_> = kit::SOUNDS
        .iter()
        .map(|s| (s.name, s.bytes.len()))
        .collect();
    assert_eq!(names.len(), FIRST);
    names.dedup();
    let all: usize = names.iter().map(|(_, len)| len).sum();
    assert!((50_000..250_000).contains(&all), "{all}");
    assert!(kit::SOUNDS.iter().all(|s| s.bytes.starts_with(b"RIFF")));
}

/// A list of actions plays its pad whichever item it is, and a list of one is every pad's.
#[test]
fn a_pad_hears_any_item() {
    let mut bench = kit(&[note(300.0, 0.3), note(900.0, 0.3)]);
    bench.press_item((bench.under, KEYS[1].play), (2, 4), 480, Edge::Down);
    let sound = bench.play(0.3);
    assert!(is_silent(&sound[..480]) && peak(&sound) > 0.45);
    bench.list("level", &[0.5]);
    let quiet = peak(&bench.play(0.3));
    assert!((quiet - 0.25).abs() < 0.01, "{quiet}");
}

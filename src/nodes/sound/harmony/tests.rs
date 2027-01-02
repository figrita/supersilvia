// SPDX-License-Identifier: AGPL-3.0-or-later

//! The arithmetic of it. What the nodes play is `tests/harmony.rs`.

use super::arpeggiator::{crossed, notes_at};
use super::chord::Chord;
use super::chordwalk::{Path, Triad};
use super::mirrornotes::{middle, mirrored};
use super::{Held, SCALES, STEPS, Scale};
use crate::nodes::rng::Rng;

#[test]
fn every_scale_has_its_steps() {
    assert!(STEPS.iter().map(|s| s.0).eq(SCALES.iter().map(|s| s.0)));
    for (name, steps) in STEPS {
        assert!(steps[0] == 0 && steps.is_sorted() && steps.iter().all(|s| *s < 12));
        let scale = Scale::named(7.0, name);
        for number in 20..100 {
            let near = scale.nearest(f64::from(number));
            let over = (near - 7.0).rem_euclid(12.0) as u8;
            assert!(steps.contains(&over), "{name} {number} {near}");
            assert!(
                (near - f64::from(number)).abs() <= 2.0,
                "{name} {number} {near}"
            );
            // There and back.
            assert_eq!(scale.step(scale.step(near, 5), -5), near);
        }
    }
}

/// What each name plays, from C4 up, in root position.
#[test]
fn a_chord_is_read_from_its_name() {
    let plays = |name: &str| -> Vec<i64> {
        let chord = Chord::read(name).unwrap_or_else(|| panic!("{name}"));
        let all = chord.voiced(4.0, "root", "written").into_iter();
        all.map(|n| n as i64 - 60).collect()
    };
    let charts: [(&str, &[i64]); 40] = [
        ("C", &[0, 4, 7]),
        ("Cmaj", &[0, 4, 7]),
        ("CM", &[0, 4, 7]),
        ("Cm", &[0, 3, 7]),
        ("C-", &[0, 3, 7]),
        ("C minor", &[0, 3, 7]),
        ("am", &[9, 12, 16]),
        ("F#m", &[6, 9, 13]),
        ("Bb", &[10, 14, 17]),
        ("B♭7", &[10, 14, 17, 20]),
        ("Cb", &[11, 15, 18]),
        ("C7", &[0, 4, 7, 10]),
        ("Cmaj7", &[0, 4, 7, 11]),
        ("CM7", &[0, 4, 7, 11]),
        ("CΔ", &[0, 4, 7, 11]),
        ("Am7", &[9, 12, 16, 19]),
        ("Cm(maj7)", &[0, 3, 7, 11]),
        ("CmM7", &[0, 3, 7, 11]),
        ("Cm7b5", &[0, 3, 6, 10]),
        ("Cø7", &[0, 3, 6, 10]),
        ("Cdim", &[0, 3, 6]),
        ("Cdim7", &[0, 3, 6, 9]),
        ("Caug", &[0, 4, 8]),
        ("C+7", &[0, 4, 8, 10]),
        ("Csus2", &[0, 2, 7]),
        ("Gsus4", &[7, 12, 14]),
        ("C7sus4", &[0, 5, 7, 10]),
        ("C5", &[0, 7]),
        ("C6", &[0, 4, 7, 9]),
        ("C6/9", &[0, 4, 7, 9, 14]),
        ("C9", &[0, 4, 7, 10, 14]),
        ("Cmaj9", &[0, 4, 7, 11, 14]),
        ("Cadd9", &[0, 4, 7, 14]),
        ("C13", &[0, 4, 7, 10, 14, 21]),
        ("C7b9", &[0, 4, 7, 10, 13]),
        ("C7#5#9", &[0, 4, 8, 10, 15]),
        ("Cmaj7#11", &[0, 4, 7, 11, 18]),
        ("C/G", &[-5, 0, 4, 7]),
        ("D/F#", &[-6, 2, 6, 9]),
        ("Cm7no5", &[0, 3, 10]),
    ];
    for (name, wants) in charts {
        assert_eq!(plays(name), wants, "{name}");
    }
    for other in [
        "", "N.C.", "Hello", "Chorus", "Drop", "Cx", "C7x", "Verse 2", "C/H", "7",
    ] {
        assert!(Chord::read(other).is_none(), "{other}");
    }
}

/// Near, whatever chord comes next is in the same octave, and a bass is under all of it.
#[test]
fn a_chord_is_voiced() {
    let voiced = |name: &str, how: &str, bass: &str| -> Vec<i64> {
        let chord = Chord::read(name).unwrap().voiced(4.0, how, bass);
        chord.into_iter().map(|n| n as i64).collect()
    };
    assert_eq!(voiced("C", "near", "written"), [55, 60, 64]);
    assert_eq!(voiced("F", "near", "written"), [57, 60, 65]);
    assert_eq!(voiced("G", "near", "written"), [55, 59, 62]);
    assert_eq!(voiced("C", "open", "written"), [52, 60, 67]);
    assert_eq!(voiced("C", "near", "always"), [48, 55, 60, 64]);
    assert_eq!(voiced("C/E", "near", "always"), [52, 55, 60, 64]);
    assert_eq!(voiced("C/E", "near", "never"), [55, 60, 64]);
    for name in ["Am7", "B13", "F#m7b5", "Db/Ab", "Gsus4"] {
        for how in ["near", "root", "open"] {
            for bass in ["written", "always"] {
                let all = voiced(name, how, bass);
                assert!(all.is_sorted_by(|a, b| a < b), "{name} {how} {all:?}");
            }
        }
    }
}

/// Over a chord each step is the next note of it, from one of its own or from between two.
#[test]
fn a_step_over_a_chord_is_a_note_of_it() {
    let hz = |number: f64| 440.0 * ((number - 69.0) / 12.0).exp2();
    let c = Scale::chord(&[hz(60.0), hz(76.0), hz(43.0), hz(60.0), 0.0]).unwrap();
    let over = |number, by| c.beside(number, by);
    assert_eq!(
        [1, 2, 3, -1].map(|by| over(60.0, by)),
        [64.0, 67.0, 72.0, 55.0]
    );
    assert_eq!(
        [1, 2, -1, -2].map(|by| over(62.0, by)),
        [64.0, 67.0, 60.0, 55.0]
    );
    assert_eq!([1, -1].map(|by| over(63.0, by)), [64.0, 60.0]);
    assert_eq!(over(62.0, 0), 62.0);
    assert!(Scale::chord(&[0.0]).is_none());
}

/// A third in C major is as the key has it, and one that is off the scale stays as far off.
#[test]
fn a_step_is_of_the_scale() {
    let major = Scale::named(0.0, "major");
    let thirds = [60, 62, 64, 65, 67, 69, 71].map(|n| major.step(f64::from(n), 2));
    assert_eq!(thirds, [64.0, 65.0, 67.0, 69.0, 71.0, 72.0, 74.0]);
    assert_eq!(major.step(60.0, 7), 72.0);
    assert_eq!(major.step(60.0, -1), 59.0);
    assert_eq!(major.step(61.0, 2), 65.0);
    assert_eq!(major.nearest(61.0), 60.0, "the lower of two");
    assert_eq!(major.nearest(59.6), 60.0, "over the octave");
}

/// C major is C minor in the mirror, G7 is D half diminished, and twice is where it was.
#[test]
fn a_mirror_turns_major_to_minor() {
    let classes = |chord: &[f64]| {
        let turned = chord.iter().map(|n| mirrored(*n, middle(0.0), true));
        let mut all: Vec<i64> = turned.map(|n| (n as i64).rem_euclid(12)).collect();
        all.sort_unstable();
        all
    };
    assert_eq!(classes(&[60.0, 64.0, 67.0]), [0, 3, 7]);
    assert_eq!(classes(&[55.0, 59.0, 62.0, 65.0]), [0, 2, 5, 8]);
    for key in 0..12 {
        let middle = middle(f64::from(key));
        for number in 0..128 {
            let number = f64::from(number);
            let near = mirrored(number, middle, true);
            assert!((near - number).abs() <= 12.0, "{number} {near}");
            assert_eq!(
                mirrored(mirrored(number, middle, false), middle, false),
                number
            );
        }
    }
}

/// Each way moves one note by a semitone or two, is its own way back, and leads to a triad.
#[test]
fn a_walk_moves_one_note() {
    let c = Triad::of(&[60.0, 64.0, 67.0]).unwrap();
    let to = |way: &str| {
        let mut path = Path::from(false);
        path.go(way);
        let chord = path.chord(c);
        (chord.root, chord.is_minor)
    };
    assert_eq!(to("parallel"), (0, true));
    assert_eq!(to("relative"), (9, true));
    assert_eq!(to("leading"), (4, true));
    for (chord, is_minor) in [([60.0, 64.0, 67.0], false), ([57.0, 60.0, 64.0], true)] {
        let from = Triad::of(&chord).unwrap();
        for way in ["parallel", "relative", "leading"] {
            let mut path = Path::from(is_minor);
            path.go(way);
            let moved: Vec<f64> = chord
                .iter()
                .map(|n| (path.moves(from, *n) - n).abs())
                .collect();
            assert_eq!(moved.iter().filter(|by| **by > 0.0).count(), 1, "{way}");
            assert!(moved.iter().all(|by| *by <= 2.0), "{way}");
            path.go(way);
            assert_eq!(path, Path::from(is_minor), "{way}");
        }
    }
}

/// However long the walk, what is heard is the chord it says, and near where it began.
#[test]
fn a_walk_stays_near() {
    let ways = [
        "leading", "parallel", "relative", "parallel", "leading", "relative",
    ];
    for every in [
        vec!["relative", "leading"],
        vec!["parallel", "leading"],
        ways.to_vec(),
    ] {
        for (chord, is_minor) in [([60.0, 64.0, 67.0], false), ([57.0, 60.0, 64.0], true)] {
            let from = Triad::of(&chord).unwrap();
            let mut path = Path::from(is_minor);
            for way in every.iter().cycle().take(200) {
                path.go(way);
                let now = chord.map(|n| path.moves(from, n));
                assert_eq!(Triad::of(&now), Some(path.chord(from)));
                let middle = now.iter().sum::<f64>() / 3.0;
                assert!((54.0..70.0).contains(&middle), "{now:?}");
            }
        }
    }
    assert_eq!(Triad::of(&[60.0, 64.0]), None);
    assert_eq!(Triad::of(&[60.0, 64.0, 67.0, 70.0]), None);
    let spread = Triad::of(&[48.0, 67.0, 72.0, 76.0]).unwrap();
    assert_eq!((spread.root, spread.is_minor), (0, false));
}

#[test]
fn an_order_is_as_it_says() {
    let held = [(64.0, 1), (60.0, 2), (67.0, 3)].map(|(number, struck)| Held {
        number,
        velocity: 1.0,
        struck,
    });
    let mut rng = Rng::from_word(1);
    let mut played = |order: &str, octaves: usize, many: u64| -> Vec<f64> {
        let steps = (0..many).flat_map(|i| notes_at(&held, order, octaves, i, &mut rng));
        steps.map(|(note, over)| note.number + over).collect()
    };
    assert_eq!(
        played("up", 2, 7),
        [60.0, 64.0, 67.0, 72.0, 76.0, 79.0, 60.0]
    );
    assert_eq!(played("down", 1, 4), [67.0, 64.0, 60.0, 67.0]);
    assert_eq!(played("updown", 1, 6), [60.0, 64.0, 67.0, 64.0, 60.0, 64.0]);
    assert_eq!(played("played", 1, 3), [64.0, 60.0, 67.0]);
    assert_eq!(played("chord", 2, 2), [60.0, 64.0, 67.0, 72.0, 76.0, 79.0]);
    let random = played("random", 1, 60);
    assert!([60.0, 64.0, 67.0].iter().all(|n| random.contains(n)));
}

/// Each step is crossed once, whichever way and wherever a tick ends.
#[test]
fn a_step_is_crossed_once() {
    assert_eq!(crossed(0.0, 0.5), [] as [f64; 0]);
    assert_eq!(crossed(0.5, 2.25), [0.5, 1.5]);
    assert_eq!(crossed(0.5, 1.0), [0.5]);
    assert_eq!(crossed(1.0, 1.5), [] as [f64; 0]);
    assert_eq!(crossed(1.5, 1.0), [0.5]);
    assert_eq!(crossed(1.0, 0.5), [] as [f64; 0]);
    assert_eq!(crossed(2.25, 0.5), [0.25, 1.25]);
}

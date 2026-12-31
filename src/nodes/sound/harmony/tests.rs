// SPDX-License-Identifier: AGPL-3.0-or-later

//! The arithmetic of it. What the nodes play is `tests/harmony.rs`.

use super::arpeggiator::{crossed, notes_at};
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

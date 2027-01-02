// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pitch Shifter: a sound higher or lower and no quicker or slower, whatever is in it.
//!
//! The last few hundredths of a second are played quicker or slower, as a tape is, so what is played gets
//! nearer to now or farther from it. Before it runs out it **jumps, to where the sound is most like what it
//! was about to play**, and fades across. On one note that is a whole number of its waves, and nothing is
//! heard of it. On a chord it is the nearest to that there is.
//!
//! [`pitchsnap`](super::pitchsnap) moves a voice and leaves its vowels. This takes anything, and the vowels go
//! along: a voice an octave up is a chipmunk.

use super::filter::Tuned;
use super::line::Line;
use super::{OUTPUT, Role, input, knob, moved};
use crate::audio::engine::{In, Io, SECOND, Unit, unit, wave};
use crate::nodes::{Category, Control, Family, NodeDef};

pub static DEF: NodeDef = NodeDef {
    slug: "pitchshifter",
    category: Category::Sound,
    family: Some(Family::Effects),
    icon: "🐿",
    label: "Pitch Shifter",
    tooltip: "A sound higher or lower by Shift, chords and drums too: 12 is an octave up. Half a \
              Mix has the sound itself beside it. A list at Shift is a chord of them, and a sound \
              there bends it. About 10 to 35 ms late. For one voice whose vowels should stay, \
              take Pitch Snap.",
    inputs: &[
        input("input", "Sound In"),
        moved(
            "shift",
            "Shift",
            Control::num(12.0, -MOST, MOST, 0.01, "st"),
        ),
        knob("mix", "Mix", Control::num(0.5, 0.0, 1.0, 0.01, "")),
    ],
    outputs: &[OUTPUT],
    sound: Some(Role::Makes(|s| {
        unit(PitchShifter {
            input: s.input("input"),
            shift: s.input("shift"),
            mix: s.input("mix"),
        })
    })),
    ..NodeDef::EMPTY
};

/// The most semitones either way.
const MOST: f32 = 24.0;

/// How far a jump goes, in samples: 8 to 24 ms, so there is a whole wave of anything over 62 Hz in it.
const NEAREST: usize = 384;
const FARTHEST: usize = 1152;

/// How much is held against how much, to find the best jump: 12.5 ms.
const LIKE: usize = 600;
/// How much of that is newer than where it is played, going up.
const NEWER: usize = 300;

/// How long the fade across is, at most.
const ACROSS: f64 = 480.0;
/// And how much nearer to now it may come in one, which is less than the least a jump gains.
const ROOM: f64 = 360.0;

/// How long Shift has been at 0 before the sound itself is played.
const RESTS: u32 = 480;

struct PitchShifter {
    input: In,
    shift: In,
    mix: In,
}

/// Something that plays the line: so far back, or the sound itself as it comes.
#[derive(Clone, Copy, PartialEq)]
enum Head {
    Now,
    Back(f64),
}

impl Head {
    fn plays(self, line: &Line, now: f64) -> f64 {
        match self {
            Self::Now => now,
            Self::Back(back) => line.read_smooth(back),
        }
    }

    /// On by a sample of a sound played so much quicker than it comes.
    fn on(&mut self, by: f64) {
        if let Self::Back(back) = self {
            *back = (*back - by).clamp(2.0, (LENGTH - 4) as f64);
        }
    }
}

/// How much of the sound is held: the farthest back it is played from, and what that is held against.
const LENGTH: usize = ROOM as usize + FARTHEST * 2 + LIKE + 8;

/// A fade across.
#[derive(Clone, Copy)]
struct Fade {
    from: Head,
    done: f64,
    long: f64,
    /// How alike the two are, from 0 to 1, by which they add up louder or quieter.
    like: f64,
}

/// Something that plays a sound higher or lower as it comes: what this node is, and a Slicer's steps.
#[derive(Clone)]
pub(super) struct Shifter {
    line: Line,
    head: Head,
    fade: Option<Fade>,
    rested: u32,
    /// What keeps what would fold over out of a sound that is going up: two filters, and what they
    /// were set for.
    smooth: Option<(f64, [Tuned; 2])>,
    z: [[f64; 2]; 2],
}

/// The best jump from `back`, farther from now or nearer to it, and how alike the two places are.
fn jump(line: &Line, back: f64, farther: bool) -> (f64, f64) {
    // All that may be looked at, in a row: the newest first.
    let here = back as usize;
    let newer = if farther { NEWER.min(here - 1) } else { 0 };
    let first = if farther {
        here - newer
    } else {
        here - FARTHEST
    };
    let mut row = [0.0f32; LIKE + FARTHEST];
    for (i, v) in row.iter_mut().enumerate() {
        *v = line.read(first + i) as f32;
    }
    // Going farther back, what is played is at its start, and the places to jump to after it. Coming
    // nearer, it is at its end, and they are before it.
    let at = |jump: usize| if farther { jump } else { FARTHEST - jump };
    let own = if farther { 0 } else { FARTHEST };
    let like = |jump: usize, step: usize| -> f64 {
        let (mine, other) = (&row[own..own + LIKE], &row[at(jump)..at(jump) + LIKE]);
        let (mut both, mut a, mut b) = (0.0f64, 1e-12f64, 1e-12f64);
        for (x, y) in mine.iter().zip(other).step_by(step) {
            let (x, y) = (f64::from(*x), f64::from(*y));
            both += x * y;
            a += x * x;
            b += y * y;
        }
        both / (a * b).sqrt()
    };
    let best = |jumps: &mut dyn Iterator<Item = usize>, step: usize| {
        jumps.fold((NEAREST, f64::MIN), |best, jump| {
            let now = like(jump, step);
            if now > best.1 { (jump, now) } else { best }
        })
    };
    let (near, _) = best(&mut (NEAREST..=FARTHEST).step_by(4), 4);
    let close = near.saturating_sub(3).max(NEAREST)..=(near + 3).min(FARTHEST);
    let (jump, like_it) = best(&mut close.into_iter(), 2);
    // A wave is seldom a whole number of samples, and a little off at every jump is out of tune: the
    // top of the curve through the three round the best.
    let mut exact = jump as f64;
    if (NEAREST + 1..FARTHEST).contains(&jump) {
        let (a, b) = (like(jump - 1, 2), like(jump + 1, 2));
        let bend = a + b - 2.0 * like_it;
        if bend < 0.0 {
            exact += ((a - b) / (2.0 * bend)).clamp(-0.5, 0.5);
        }
    }
    let (jump, like) = (exact, like_it);
    let to = if farther { back + jump } else { back - jump };
    (to, like.clamp(0.0, 1.0))
}

impl Shifter {
    pub(super) fn new() -> Self {
        Self {
            line: Line::new(LENGTH),
            head: Head::Now,
            fade: None,
            rested: RESTS,
            smooth: None,
            z: [[0.0; 2]; 2],
        }
    }

    fn goes(&mut self, to: Head, long: f64, like: f64) {
        self.fade = Some(Fade {
            from: self.head,
            done: 0.0,
            long,
            like,
        });
        self.head = to;
    }

    /// Another place to play from, where this one is about to run out.
    fn turns(&mut self, by: f64, rests: bool) {
        // Going up, as long a fade as there is room for.
        let long = if by > 0.0 {
            ACROSS.min(ROOM / by)
        } else {
            ACROSS
        };
        match self.head {
            Head::Now if rests => {}
            Head::Now => self.goes(Head::Back(2.0 + long * by.max(0.0)), long, 1.0),
            Head::Back(_) if rests && self.rested >= RESTS => self.goes(Head::Now, long, 1.0),
            Head::Back(back) => {
                let farther = by > 0.0 && back <= 3.0 + long * by;
                if farther || (by <= 0.0 && back >= (FARTHEST + 4) as f64) {
                    let (to, like) = jump(&self.line, back, farther);
                    self.goes(Head::Back(to), long, like);
                }
            }
        }
    }

    /// On by a sample `x`, and what is played of it `shift` semitones up.
    pub(super) fn step(&mut self, shift: f64, x: f64) -> f64 {
        let most = f64::from(MOST);
        let shift = shift.clamp(-most, most);
        let rests = shift.abs() < 0.005;
        self.rested = if rests {
            (self.rested + 1).min(RESTS)
        } else {
            0
        };
        let by = if rests {
            0.0
        } else {
            wave::exp2(shift / 12.0) - 1.0
        };

        let up = (by.max(0.0) * 64.0).ceil() / 64.0;
        if self
            .smooth
            .is_none_or(|(was, _)| was.to_bits() != up.to_bits())
        {
            let at = 0.42 * SECOND / (1.0 + up);
            // The two halves of a filter of 24 dB an octave that is flat up to it.
            self.smooth = Some((up, [0.541, 1.307].map(|q| Tuned::new(at, q))));
        }
        let mut kept = x;
        if let Some((_, both)) = self.smooth {
            for (tuned, z) in both.iter().zip(&mut self.z) {
                kept = tuned.step(z, kept).0;
            }
        }
        self.line.write(if by > 0.0 { kept } else { x });

        if self.fade.is_none() {
            self.turns(by, rests);
        }
        let mut wet = self.head.plays(&self.line, x);
        if let Some(mut fade) = self.fade {
            let b = fade.done / fade.long;
            let b = b * b * (3.0 - 2.0 * b);
            let a = 1.0 - b;
            let even = (a * a + b * b + 2.0 * a * b * fade.like).sqrt();
            wet = (fade.from.plays(&self.line, x) * a + wet * b) / even;
            fade.from.on(by);
            fade.done += 1.0;
            self.fade = (fade.done < fade.long).then_some(fade);
        }
        self.head.on(by);
        wet
    }
}

impl Unit for PitchShifter {
    type State = Shifter;

    fn start(&self) -> Shifter {
        Shifter::new()
    }

    fn step(&self, s: &mut Shifter, io: &Io<'_>) -> f64 {
        let x = io.get(self.input);
        let wet = s.step(io.get(self.shift), x);
        let mix = io.get(self.mix).clamp(0.0, 1.0);
        x * (1.0 - mix) + wet * mix
    }
}

#[cfg(test)]
mod tests {
    use crate::nodes::action::Edge;
    use crate::nodes::sound::bench::{Bench, level, power_at};

    fn shifted(pitches: &[f64], shift: f64) -> Vec<f32> {
        let mut bench = Bench::new("pitchshifter");
        bench.set("mix", 1.0);
        bench.set("shift", shift);
        let mut sum = None;
        for pitch in pitches {
            let tone = bench.add("tone");
            bench.set_of(tone, "pitch", *pitch);
            bench.set_of(tone, "level", 0.3);
            sum = Some(match sum {
                None => (tone, "sound"),
                Some((was, out)) => {
                    let add = bench.add("add");
                    bench.cable(was, out, add, "a");
                    bench.cable(tone, "sound", add, "b");
                    (add, "output")
                }
            });
        }
        let (from, out) = sum.unwrap();
        bench.cable(from, out, bench.under, "input");
        bench.play(3.0)[48_000..].to_vec()
    }

    /// One note comes out where it should, as loud, and with next to nothing beside it.
    #[test]
    fn a_note_is_moved_and_is_still_one_note() {
        for pitch in [82.4, 110.0, 440.0, 1318.5] {
            for shift in [-24.0, -12.0, -5.0, 0.1, 3.0, 7.0, 12.0, 24.0] {
                let sound = shifted(&[pitch], shift);
                let to = pitch * 2f64.powf(shift / 12.0);
                // What a sine as loud as the tone has at its pitch, through the same window.
                let there = 10.0 * (power_at(&sound, to) / (0.3f64 / 4.0).powi(2)).log10();
                assert!(there.abs() < 0.5, "{pitch} by {shift}: {there} dB");
                let all = 20.0 * (level(&sound) / (0.3 / 2f64.sqrt())).log10();
                assert!(all.abs() < 0.5, "{pitch} by {shift}: {all} dB in all");
            }
        }
    }

    /// Each note of a chord is there, and about as loud.
    #[test]
    fn a_chord_is_moved_whole() {
        let chord = [220.0, 277.18, 329.63];
        for shift in [-12.0, 5.0, 12.0] {
            let sound = shifted(&chord, shift);
            for pitch in chord {
                let to = pitch * 2f64.powf(shift / 12.0);
                // A tenth of a second at a time: what matters is that it is there all along.
                let pieces = sound.as_chunks::<4800>().0.iter();
                let sum: f64 = pieces.map(|p| power_at(p, to)).sum();
                let there = sum / (sound.len() / 4800) as f64 / (0.3f64 / 4.0).powi(2);
                let there = 10.0 * there.log10();
                assert!(there > -3.0, "{pitch} by {shift}: {there} dB");
            }
        }
    }

    /// At a Shift of 0 it is the sound, to the bit, whatever Mix is.
    #[test]
    fn at_nought_it_is_the_sound_itself() {
        let play = |slug: &str| {
            let mut bench = Bench::new(slug);
            if slug == "hiss" {
                return bench.play(0.5);
            }
            bench.set("shift", 0.0);
            bench.set("mix", 1.0);
            let hiss = bench.add("hiss");
            bench.cable(hiss, "sound", bench.under, "input");
            bench.play(0.5)
        };
        let level_of = |v: &[f32]| level(v);
        assert!((level_of(&play("hiss")) - level_of(&play("pitchshifter"))).abs() < 0.01);
        let sound = shifted(&[440.0], 0.0);
        let plain = {
            let mut bench = Bench::new("tone");
            bench.set("pitch", 440.0);
            bench.set("level", 0.3);
            bench.play(3.0)[48_000..].to_vec()
        };
        assert_eq!(sound, plain);
    }

    /// Shift thrown about by a tone, through 0 and back: no click, and no louder than it came.
    #[test]
    fn it_bends_without_a_click() {
        let mut bench = Bench::new("pitchshifter");
        bench.set("mix", 1.0);
        let (mover, wide, tone) = (bench.add("tone"), bench.add("formula"), bench.add("tone"));
        bench.set_of(mover, "pitch", 1.5);
        bench.set_of(mover, "level", 1.0);
        bench.formula(wide, "a * 12");
        bench.cable(mover, "sound", wide, "a");
        bench.cable(wide, "output", bench.under, "shift");
        bench.set_of(tone, "pitch", 220.0);
        bench.set_of(tone, "level", 0.3);
        bench.cable(tone, "sound", bench.under, "input");
        let sound = bench.play(4.0);
        let step = sound[4800..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        // The steepest a sine of 0.3 an octave up is, and a little.
        let steepest = 0.3 * std::f32::consts::TAU * 440.0 / 48_000.0;
        assert!(step < steepest * 1.3, "{step} {steepest}");
    }

    /// A list at Shift is a voice an item.
    #[test]
    fn a_list_of_shifts_is_a_chord() {
        let mut bench = Bench::new("pitchshifter");
        bench.list("shift", &[0.0, 4.0, 7.0]);
        let tone = bench.add("tone");
        bench.cable(tone, "sound", bench.under, "input");
        assert_eq!(bench.voices(bench.under), 3);
    }

    /// How late a click is, in ms, which is what the words on the node say.
    #[test]
    fn it_is_as_late_as_it_says() {
        for shift in [-12.0, 7.0, 12.0] {
            for at in [0i64, 700, 1900, 3100] {
                let mut bench = Bench::new("pitchshifter");
                bench.set("mix", 1.0);
                bench.set("shift", shift);
                let (tone, gate, both) = (
                    bench.add("tone"),
                    bench.add("envelope"),
                    bench.add("multiply"),
                );
                let hit = 24_000 + at;
                bench.press_of(gate, "gate", hit, Edge::Down);
                bench.cable(tone, "sound", both, "a");
                bench.cable(gate, "sound", both, "b");
                bench.cable(both, "output", bench.under, "input");
                let sound = bench.play(1.0);
                let first = sound.iter().position(|v| v.abs() > 0.02).unwrap();
                let late = (first as f64 - hit as f64) / 48.0;
                assert!((0.0..50.0).contains(&late), "{shift} {at}: {late} ms");
            }
        }
    }
}

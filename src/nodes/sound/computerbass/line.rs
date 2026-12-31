// SPDX-License-Identifier: AGPL-3.0-or-later

//! The line a Computer Bass plays: sixteen steps as a hand sees them, what a clock makes of them, and
//! the dice that write a new one.
//!
//! **A step is what the machine of 1981 had**: a note of thirteen, a switch an octave down and one up,
//! an accent, a slide, and whether it is a note, a rest or held on from the step before.
//!
//! **A gate is 3½ of the six clocks of a step long** (Robin Whittle's notes on the slide). A step that
//! slides keeps it down until the next, and the next note is one that slides there. So a slide is a note
//! that begins before the one before it has ended, which is what it is to any synth that this plays.
//!
//! **The dice are weighed by ear** toward lines that work: mostly the root, few other notes and those
//! again and again, jumps of an octave, accents off the beat, and slides into the accents. The same
//! seed gives the same line.

use super::super::hiss::Dice;
use crate::graph::Value;
use crate::nodes::phasor::REACH;
use crate::nodes::sequencer::Went;
use crate::timeline::notes::{NoteId, Said, Sounding};

/// The most steps there are.
pub const STEPS: usize = 16;

/// The key of a step at its lowest with neither octave switch on: the second C under middle C.
pub const LOWEST: u8 = 36;
/// How many notes there are on one: a C to the next.
pub const NOTES: u8 = 13;

/// How much of a step a gate is down for.
pub const GATE: f64 = 3.5 / 6.0;

/// How hard a note of the line is played, and one with an accent.
pub const PLAIN: f32 = 0.6;
pub const ACCENT: f32 = 1.0;

/// The rows a line is written in ([`Line::written`]): what a step is, its note, its octave, its accent
/// and its slide.
pub const ROWS: usize = 5;
const NOTE_NAMES: &[u8; NOTES as usize] = b"0123456789abc";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Rest,
    Note,
    /// The step before goes on in it.
    Tie,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Step {
    pub kind: Kind,
    /// Semitones over C, 0 to 12.
    pub note: u8,
    /// −1, 0 or 1.
    pub octave: i8,
    pub accent: bool,
    pub slide: bool,
}

impl Step {
    /// Its key, as MIDI counts them.
    pub fn key(&self) -> u8 {
        (i16::from(LOWEST) + i16::from(self.note) + 12 * i16::from(self.octave)) as u8
    }

    /// Put on a key, or on that note in the nearest octave there is.
    #[must_use]
    pub fn on(self, key: i32) -> Self {
        let mut off = key - i32::from(LOWEST);
        while off < -12 {
            off += 12;
        }
        while off > 24 {
            off -= 12;
        }
        let octave = if off < 0 { -1 } else { i32::from(off > 12) };
        Self {
            note: (off - 12 * octave) as u8,
            octave: octave as i8,
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Line {
    pub steps: [Step; STEPS],
}

impl Line {
    /// The line a node holds. What cannot be read is a rest on its lowest note.
    pub fn read(value: Option<&Value>) -> Self {
        let rows = value.and_then(Value::cells).unwrap_or_default();
        let cell = |row: usize, i: usize| rows.get(row)?.as_bytes().get(i).copied();
        let step = |i: usize| Step {
            kind: match cell(0, i) {
                Some(b'x') => Kind::Note,
                Some(b'-') => Kind::Tie,
                _ => Kind::Rest,
            },
            note: cell(1, i)
                .and_then(|c| NOTE_NAMES.iter().position(|n| *n == c))
                .unwrap_or(0) as u8,
            octave: match cell(2, i) {
                Some(b'^') => 1,
                Some(b'v') => -1,
                _ => 0,
            },
            accent: cell(3, i) == Some(b'x'),
            slide: cell(4, i) == Some(b'x'),
        };
        Self {
            steps: std::array::from_fn(step),
        }
    }

    /// As it is kept: a row of sixteen letters for each part of a step.
    pub fn written(&self) -> Value {
        let lit = |on: bool| if on { 'x' } else { '.' };
        Value::written(ROWS, STEPS, |row, i| {
            let step = &self.steps[i];
            match row {
                0 => match step.kind {
                    Kind::Rest => '.',
                    Kind::Note => 'x',
                    Kind::Tie => '-',
                },
                1 => char::from(NOTE_NAMES[usize::from(step.note.min(NOTES - 1))]),
                2 => match step.octave {
                    1.. => '^',
                    0 => '.',
                    _ => 'v',
                },
                3 => lit(step.accent),
                _ => lit(step.slide),
            }
        })
    }

    /// The first `long` steps, gone round.
    pub fn round(&self, long: usize) -> Round<'_> {
        Round(&self.steps[..long.clamp(1, STEPS)])
    }
}

/// The steps a line goes round. A step is counted from the beginning of the clock, and may be under 0.
#[derive(Clone, Copy)]
pub struct Round<'a>(&'a [Step]);

impl Round<'_> {
    fn long(self) -> i64 {
        self.0.len() as i64
    }

    fn at(self, i: i64) -> Step {
        self.0[i.rem_euclid(self.long()) as usize]
    }

    /// The step the note that sounds in `i` begins on. None in a rest.
    pub fn head(self, i: i64) -> Option<i64> {
        match self.at(i).kind {
            Kind::Rest => return None,
            Kind::Note => return Some(i),
            Kind::Tie => {}
        }
        for step in (i - self.long()..i).rev() {
            match self.at(step).kind {
                Kind::Note => return Some(step),
                // After a rest there is nothing to go on from.
                Kind::Rest => return Some(step + 1),
                Kind::Tie => {}
            }
        }
        // All of it is held: one note, begun again each time round.
        Some(i - i.rem_euclid(self.long()))
    }

    /// Whether the gate stays down from the step before `i` into it.
    pub fn joins(self, i: i64) -> bool {
        match (self.head(i - 1), self.head(i)) {
            (Some(before), Some(now)) => before == now || self.at(i - 1).slide,
            _ => false,
        }
    }

    /// How many steps it is until it is the same again, by what is heard of it.
    pub fn repeats(self) -> usize {
        let long = self.0.len();
        let heard = |i: i64| {
            let head = self.head(i);
            let of = head.map(|head| {
                let step = self.at(head);
                (i - head, step.key(), step.accent)
            });
            (of, self.joins(i))
        };
        let all: Vec<_> = (0..self.long()).map(heard).collect();
        let is_same = |by: usize| (0..long).all(|i| all[i] == all[(i + by) % long]);
        let by = (1..long).find(|by| long.is_multiple_of(*by) && is_same(*by));
        by.unwrap_or(long)
    }
}

/// What plays a line by a [`Clock`]: which note of it sounds.
#[derive(Default)]
pub struct Player {
    /// The step the note that sounds began on, and what it is let go of by.
    on: Option<(i64, Sounding)>,
    /// How many notes it has played.
    many: u32,
    /// The step it was last on.
    current: Option<i64>,
    /// The clock was put in the middle of a step, which is still to be played.
    landed: bool,
    /// The clock was put on a step, which sounds, and has not moved since.
    standing: bool,
}

/// What is said over a tick, and when in it, in seconds.
pub type Told = Vec<(Said, f64)>;

impl Player {
    /// The step it is on.
    pub fn place(&self) -> Option<i64> {
        self.current
    }

    pub fn let_go(&mut self, at: f64, told: &mut Told) {
        told.extend(self.on.take().map(|(_, on)| (Said::Off(on), at)));
    }

    /// Come to step `i`, out of the one that the gate is down from into it where that `joins`.
    fn arrive(&mut self, line: Round<'_>, (i, joins): (i64, bool), at: f64, told: &mut Told) {
        self.current = Some(i);
        let Some(head) = line.head(i) else {
            return self.let_go(at, told);
        };
        if joins && self.on.is_some_and(|(on, _)| on == head) {
            return;
        }
        if !joins {
            self.let_go(at, told);
        }
        let step = line.at(head);
        self.many = self.many.wrapping_add(1);
        let on = Sounding {
            id: NoteId(self.many),
            key: step.key(),
        };
        let velocity = if step.accent { ACCENT } else { PLAIN };
        told.push((
            Said::On {
                id: on.id,
                key: on.key,
                velocity,
            },
            at,
        ));
        // One that slides is there before the one it comes from has gone.
        self.let_go(at, told);
        self.on = Some((head, on));
    }

    /// Play what `went` says of the clock, which counts steps, in a tick of `dt` seconds. It `runs`
    /// where something moves the clock.
    pub fn go(&mut self, line: Round<'_>, went: Went, (dt, runs): (f64, bool), told: &mut Told) {
        let (from, to) = match went {
            Went::First(at) | Went::Jumped(at) => {
                self.let_go(0.0, told);
                let whole = at.round();
                self.standing = runs && (at - whole).abs() <= REACH;
                self.landed = !self.standing;
                if self.standing {
                    self.arrive(line, (whole as i64, false), 0.0, told);
                }
                return;
            }
            Went::Stood(_) => {
                if !(self.standing && runs) {
                    self.let_go(0.0, told);
                }
                return;
            }
            Went::Moved(from, to) => (from, to),
        };
        self.standing = false;
        let landed = std::mem::take(&mut self.landed);
        // Backwards is the same with every place turned round zero: a step is come to at its end, and
        // the one after it is the one before.
        let way = if to < from { -1.0 } else { 1.0 };
        let (from, to) = (from * way, to * way);
        let when = |place: f64| ((place - from) / (to - from)).clamp(0.0, 1.0) * dt;
        let is_due = |place: f64| place > from + REACH && place <= to + REACH;
        let mut edge = from.floor();
        // A clock that goes further than a bar in a tick has jumped, so these are few.
        while edge <= to + REACH {
            // The step from here on, and whether its gate comes to it and goes on out of it.
            let (i, comes, goes) = if way > 0.0 {
                let i = edge as i64;
                (i, line.joins(i), line.joins(i + 1))
            } else {
                let i = -(edge as i64) - 1;
                (i, line.joins(i + 1), line.joins(i))
            };
            // Come to, or landed in no further than a tick goes.
            let is_near = landed && edge <= from + REACH && from - edge <= to - from + REACH;
            if is_due(edge) || is_near {
                self.arrive(line, (i, comes), when(edge), told);
            }
            if is_due(edge + GATE) && !goes {
                self.let_go(when(edge + GATE), told);
            }
            edge += 1.0;
        }
    }
}

/// What a roll of the dice is to keep to: shares are 0 to 1.
#[derive(Debug, Clone, Copy)]
pub struct Wants {
    /// The note the line stands on, 0 to 11 over C.
    pub root: u8,
    /// The notes there are, in semitones over the root.
    pub scale: &'static [u8],
    /// How many of the steps are notes, how many of the notes are accents and how many slide.
    pub notes: f64,
    pub accents: f64,
    pub slides: f64,
    /// How many of the notes jump an octave.
    pub octaves: f64,
    pub long: usize,
}

/// How likely each step of a beat is to have a note, and to have an accent.
const BEAT: [f64; 4] = [1.0, 0.75, 1.15, 0.9];
const ACCENTS: [f64; 4] = [0.8, 0.8, 1.2, 1.3];

/// How likely each semitone over the root is to be one of the few notes of a line.
const LIKELY: [f64; 12] = [0.0, 0.5, 0.35, 1.5, 0.5, 0.8, 0.6, 1.4, 0.5, 0.5, 1.3, 0.35];

/// A number 0 to 1.
fn roll(dice: &mut Dice) -> f64 {
    dice.roll() * 0.5 + 0.5
}

/// So many of the places that `weight` gives any, each the likelier the more it is.
fn pick(dice: &mut Dice, many: usize, weights: &[f64]) -> Vec<bool> {
    let mut left = weights.to_vec();
    let mut picked = vec![false; weights.len()];
    for _ in 0..many {
        let all: f64 = left.iter().sum();
        if all <= 0.0 {
            break;
        }
        let mut at = roll(dice) * all;
        let place = left.iter().position(|weight| {
            at -= weight;
            at < 0.0 && *weight > 0.0
        });
        let last = || left.iter().rposition(|weight| *weight > 0.0);
        if let Some(i) = place.or_else(last) {
            (picked[i], left[i]) = (true, 0.0);
        }
    }
    picked
}

fn share(of: usize, part: f64) -> usize {
    (of as f64 * part.clamp(0.0, 1.0)).round() as usize
}

impl Line {
    /// A new line of the dice.
    pub fn rolled(seed: u64, wants: &Wants) -> Self {
        let mut dice = Dice::new(seed);
        // The first few of a seed are alike.
        for _ in 0..8 {
            dice.roll();
        }
        let dice = &mut dice;
        let long = wants.long.clamp(1, STEPS);
        let mut line = Self::default();

        // It begins on its root, so that where it begins is heard.
        let many = share(long, wants.notes).max(1);
        let weights: Vec<f64> = (0..long)
            .map(|i| if i == 0 { 0.0 } else { BEAT[i % 4] })
            .collect();
        let mut is_note = pick(dice, many - 1, &weights);
        is_note[0] = true;

        // Two or three notes beside the root, and no more in one line.
        let degrees: Vec<f64> = wants
            .scale
            .iter()
            .map(|at| LIKELY[usize::from(at % 12)])
            .collect();
        let few = if roll(dice) < 0.5 { 2 } else { 3 };
        let few = pick(dice, few, &degrees);
        let few: Vec<u8> = wants
            .scale
            .iter()
            .zip(few)
            .filter_map(|(at, is)| is.then_some(*at))
            .collect();
        // From G up the root is the one under, which leaves the line in the bass.
        let root = i32::from(LOWEST) + i32::from(wants.root) - if wants.root > 6 { 12 } else { 0 };
        let jumps: Vec<f64> = is_note
            .iter()
            .enumerate()
            .map(|(i, is)| if *is && i > 0 { 1.0 } else { 0.0 })
            .collect();
        let jumps = pick(dice, share(many, wants.octaves), &jumps);

        let mut before = 0;
        for (i, jumps) in jumps.iter().enumerate() {
            let is = is_note.get(i).copied().unwrap_or(false);
            let (which, up) = (roll(dice), roll(dice));
            let from = (roll(dice) * few.len() as f64) as usize;
            let off = if i == 0 || which < 0.42 || few.is_empty() {
                0
            } else if which < 0.62 {
                before
            } else {
                few[from.min(few.len() - 1)]
            };
            if is {
                before = off;
            }
            let mut key = root + i32::from(off);
            if is && *jumps {
                key += if up < 0.7 { 12 } else { -12 };
            }
            let step = Step::default().on(key);
            line.steps[i] = Step {
                kind: if is { Kind::Note } else { Kind::Rest },
                ..step
            };
        }

        // An accent wants to be off the beat, and on a note that jumps.
        let weights: Vec<f64> = (0..long)
            .map(|i| match is_note[i] {
                true if jumps[i] => ACCENTS[i % 4] * 1.6,
                true => ACCENTS[i % 4],
                false => 0.0,
            })
            .collect();
        for (i, is) in pick(dice, share(many, wants.accents), &weights)
            .into_iter()
            .enumerate()
        {
            line.steps[i].accent = is;
        }

        // A slide wants to go somewhere, and into an accent.
        let weights: Vec<f64> = (0..long)
            .map(|i| {
                let (from, to) = (line.steps[i], line.steps[(i + 1) % long]);
                if from.kind == Kind::Rest || to.kind == Kind::Rest || long == 1 {
                    return 0.0;
                }
                let moves = if from.key() == to.key() { 0.15 } else { 1.0 };
                moves * if to.accent { 2.5 } else { 1.0 }
            })
            .collect();
        for (i, is) in pick(dice, share(many, wants.slides), &weights)
            .into_iter()
            .enumerate()
        {
            line.steps[i].slide = is;
        }

        // A rest after a note is held on now and then, never the whole of a gap of two.
        for i in 1..long {
            let is_gap = line.steps[i].kind == Kind::Rest;
            let is_held = roll(dice) < 0.18;
            if is_gap && is_held && line.steps[i - 1].kind == Kind::Note {
                line.steps[i].kind = Kind::Tie;
            }
        }
        line
    }
}

/// What a new node plays.
pub fn first() -> Value {
    let rows = [
        "xx.xxx.xx.xxx.xx",
        "00000a0003000070",
        ".^...........^..",
        ".x....x...x..x..",
        "...x.......x..x.",
    ];
    Value::Cells(rows.map(str::to_owned).to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sound::pitchsnap::SCALES;

    fn line(rows: [&str; ROWS]) -> Line {
        Line::read(Some(&Value::Cells(rows.map(str::to_owned).to_vec())))
    }

    #[test]
    fn it_is_read_as_it_was_written() {
        let one = Line::read(Some(&first()));
        assert_eq!(Line::read(Some(&one.written())), one);
        assert_eq!(one.written(), first());
        assert_eq!(Line::read(None), Line::default());
        assert_eq!(
            Line::read(Some(&Value::Cells(vec!["x?".into()]))).steps[1].kind,
            Kind::Rest
        );
    }

    /// What is said of a line of four steps, a step a second, and the step it is said at.
    fn told(rows: [&str; ROWS], long: usize, ways: &[(f64, f64)]) -> Vec<(char, u8, f64)> {
        let line = line(rows);
        let (mut player, mut all) = (Player::default(), Vec::new());
        let mut before = 0.0;
        for (i, (from, to)) in ways.iter().enumerate() {
            let mut told = Told::new();
            let dt = (to - from).abs();
            if i == 0 {
                player.go(line.round(long), Went::First(*from), (0.0, true), &mut told);
            }
            player.go(
                line.round(long),
                Went::Moved(*from, *to),
                (dt, true),
                &mut told,
            );
            all.extend(told.iter().map(|(said, at)| match said {
                Said::On { key, .. } => ('+', *key, before + at),
                Said::Off(on) => ('-', on.key, before + at),
            }));
            before += dt;
        }
        all
    }

    fn is(all: &[(char, u8, f64)], want: &[(char, u8, f64)]) {
        assert_eq!(all.len(), want.len(), "{all:?}");
        for (a, b) in all.iter().zip(want) {
            assert!(
                (a.0, a.1) == (b.0, b.1) && (a.2 - b.2).abs() < 1e-9,
                "{all:?} and not {want:?}"
            );
        }
    }

    /// A gate is 3½ clocks of six, a tie holds it, and a note that is slid to begins before the last
    /// has ended.
    #[test]
    fn it_is_played_as_the_machine_did() {
        let rows = ["xx-x", "0357", "....", "....", ".xx."];
        let (a, b, c) = (LOWEST, LOWEST + 3, LOWEST + 7);
        let want = [
            ('+', a, 0.0),
            ('-', a, GATE),
            ('+', b, 1.0),
            ('+', c, 3.0),
            ('-', b, 3.0),
            ('-', c, 3.0 + GATE),
        ];
        is(&told(rows, 4, &[(0.0, 3.9)]), &want);
        // However the ticks cut it.
        let cut: Vec<_> = (0..39)
            .map(|i| (f64::from(i) * 0.1, f64::from(i + 1) * 0.1))
            .collect();
        is(&told(rows, 4, &cut), &want);
    }

    /// Backwards the same steps come the other way, each as long.
    #[test]
    fn it_is_played_backwards() {
        let rows = ["xx-x", "0357", "....", "....", ".xx."];
        let (a, b, c) = (LOWEST, LOWEST + 3, LOWEST + 7);
        let all = told(rows, 4, &[(4.5, 0.05)]);
        // It comes into the first step of the next round halfway.
        is(
            &all,
            &[
                ('+', a, 0.0),
                ('-', a, GATE - 0.5),
                ('+', c, 0.5),
                ('+', b, 1.5),
                ('-', c, 1.5),
                ('-', b, 2.5 + GATE),
                ('+', a, 3.5),
                ('-', a, 3.5 + GATE),
            ],
        );
    }

    /// A shorter line comes round sooner, and one that repeats in itself says so.
    #[test]
    fn it_repeats_after_what_is_heard_of_it() {
        let one = line(["x.x.x.x.x.x.x.x.", "0000000000000000", "", "", ""]);
        assert_eq!(one.round(16).repeats(), 2);
        assert_eq!(one.round(5).repeats(), 5);
        // What a rest would have played is not heard.
        let one = line(["x.x.x.x.x.x.x.x.", "0c0101010101010b", "", ".x.....", ""]);
        assert_eq!(one.round(16).repeats(), 2);
        assert_eq!(Line::default().round(16).repeats(), 1);
        let held = line(["----------------", "0000000000000000", "", "", ""]);
        assert_eq!(held.round(16).head(21), Some(16));
    }

    fn wants(root: u8, scale: &'static [u8]) -> Wants {
        Wants {
            root,
            scale,
            notes: 0.75,
            accents: 0.3,
            slides: 0.3,
            octaves: 0.25,
            long: 16,
        }
    }

    /// Every note of every roll is one of the scale over the root, and the first is the root.
    #[test]
    fn a_roll_is_in_its_scale() {
        for (name, scale) in SCALES {
            for root in 0..12 {
                for seed in 0..60 {
                    let line = Line::rolled(seed, &wants(root, scale));
                    for step in &line.steps {
                        let off = (step.key() + 12 - root) % 12;
                        assert!(scale.contains(&off), "{name} {root} {seed}: {step:?}");
                        assert!((24..=60).contains(&step.key()));
                    }
                    let first = line.steps[0];
                    assert_eq!((first.kind, first.key() % 12), (Kind::Note, root));
                }
            }
        }
    }

    /// It has as many notes, accents, slides and jumps as were asked for, and its slides go somewhere.
    #[test]
    fn a_roll_is_what_was_asked_for() {
        let minor = SCALES[2].1;
        let (mut roots, mut notes, mut into, mut slides) = (0, 0, 0, 0);
        for seed in 0..300 {
            let line = Line::rolled(seed, &wants(9, minor));
            let count = |is: fn(&Step) -> bool| line.steps.iter().filter(|s| is(s)).count();
            assert_eq!(count(|s| s.kind == Kind::Note), 12);
            assert_eq!(count(|s| s.accent), 4);
            let slid = count(|s| s.slide);
            assert!((2..=4).contains(&slid), "{slid}");
            for (i, step) in line.steps.iter().enumerate() {
                let next = line.steps[(i + 1) % STEPS];
                if step.slide {
                    assert!(step.kind == Kind::Note && next.kind == Kind::Note);
                    slides += 1;
                    into += usize::from(next.accent);
                }
                if step.kind == Kind::Note {
                    notes += 1;
                    roots += usize::from(step.key() % 12 == 9);
                }
                assert!(!step.accent || step.kind == Kind::Note);
            }
            assert_eq!(line, Line::rolled(seed, &wants(9, minor)), "the same again");
        }
        assert!(
            (0.4..0.7).contains(&(roots as f64 / notes as f64)),
            "{roots} of {notes}"
        );
        // A third of the notes are accents, and more of the slides go to one.
        assert!(into as f64 / slides as f64 > 0.45, "{into} of {slides}");
    }

    /// The ends of what can be asked for: every step a note, and one alone.
    #[test]
    fn a_roll_goes_from_one_note_to_all() {
        let all = Wants {
            notes: 1.0,
            accents: 1.0,
            slides: 1.0,
            octaves: 1.0,
            ..wants(0, SCALES[0].1)
        };
        let line = Line::rolled(3, &all);
        assert!(
            line.steps
                .iter()
                .all(|s| s.kind == Kind::Note && s.accent && s.slide)
        );
        let none = Wants {
            notes: 0.0,
            accents: 0.0,
            slides: 0.0,
            octaves: 0.0,
            long: 5,
            ..all
        };
        let line = Line::rolled(3, &none);
        let heard = line.steps.iter().filter(|s| s.kind == Kind::Note).count();
        assert_eq!(heard, 1);
        assert!(line.steps[5..].iter().all(|s| s.kind == Kind::Rest));
    }
}

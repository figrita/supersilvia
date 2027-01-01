// SPDX-License-Identifier: AGPL-3.0-or-later

//! Arpeggiator: the notes that are held, one at a time, by the clock.
//!
//! **A step is a crossing of the clock's own count**, read by a sequencer's [`Clock`], so it is together
//! with every sequencer and Piano Roll on the same Time. A new chord begins at its first note, on the next step.
//! An event into Step plays it instead of the clock, a note for as long as the event is down.

use super::{Did, Heard, Held, INPUT, publish};
use crate::graph::NodeId;
use crate::graph::PortType::{Action, UniformNumber};
use crate::nodes::action::{Event, Gate};
use crate::nodes::phasor::REACH;
use crate::nodes::rng::Rng;
use crate::nodes::sequencer::{Clock, Went};
use crate::nodes::voices::{MOST, Note, Voices};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    TickContext, Timing, noterow, timing,
};

const STEP: &str = "step";
const OCTAVES: &str = "octaves";
const GATE_LENGTH: &str = "gateLength";
const ORDER: &str = "order";
const RATE: &str = "rate";

/// Never known to come back, since what is held says it.
const TIMING: Timing = Timing::repeating(0.5, |_| None).open(|_| true);

pub static DEF: NodeDef = NodeDef {
    slug: "arpeggiator",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🪕",
    label: "Arpeggiator",
    tooltip: "Plays the notes you hold one after another, in time. Order is which comes next, and \
              Octaves goes on with the same notes higher up. Gate is how long each is held. Speed 1 \
              is 120 beats a minute, or cable a Master Gear a bar long into Time. Cable an event into \
              Step to play a note on each one.",
    inputs: timing::inputs![
        TIMING;
        INPUT,
        InputDef {
            key: STEP,
            label: "Step",
            ty: Action,
            control: Control::Press,
        },
        InputDef {
            key: OCTAVES,
            label: "Octaves",
            ty: UniformNumber,
            control: Control::num(2.0, 1.0, 4.0, 1.0, ""),
        },
        InputDef {
            key: GATE_LENGTH,
            label: "Gate",
            ty: UniformNumber,
            control: Control::num(0.5, 0.05, 1.0, 0.01, ""),
        },
    ],
    timing: Some(TIMING),
    options: timing::options![
        OptionDef {
            key: ORDER,
            label: "Order",
            default: "up",
            choices: &[
                ("up", "Up"),
                ("down", "Down"),
                ("updown", "Up and Down"),
                ("played", "As Played"),
                ("random", "Random"),
                ("chord", "Chord"),
            ],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: RATE,
            label: "Rate",
            default: "16",
            choices: &[
                ("4", "1/4"),
                ("6", "1/4 Triplet"),
                ("8", "1/8"),
                ("12", "1/8 Triplet"),
                ("16", "1/16"),
                ("24", "1/16 Triplet"),
                ("32", "1/32"),
            ],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    row_headings: timing::ROW_HEADINGS,
    outputs: noterow::OUTPUTS,
    cpu: Some(CpuDef {
        create: || Box::new(Arpeggiator::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The notes of the step at `count`, each with how many octaves over itself it is played.
pub(super) fn notes_at(
    held: &[Held],
    order: &str,
    octaves: usize,
    count: u64,
    rng: &mut Rng,
) -> Vec<(Held, f64)> {
    let mut held = held.to_vec();
    if order == "played" {
        held.sort_by_key(|note| note.struck);
    } else {
        held.sort_by(|a, b| a.number.total_cmp(&b.number));
    }
    let over = |octave: usize| 12.0 * octave as f64;
    let count = count as usize;
    if held.is_empty() {
        return Vec::new();
    }
    if order == "chord" {
        let octave = over(count % octaves);
        return held.into_iter().map(|note| (note, octave)).collect();
    }
    let all = held.len() * octaves;
    let place = match order {
        "down" => all - 1 - count % all,
        "updown" if all > 1 => {
            // The two ends once each.
            let round = 2 * all - 2;
            let place = count % round;
            place.min(round - place)
        }
        "random" => (rng.next_f32() * all as f32) as usize % all,
        _ => count % all,
    };
    vec![(held[place % held.len()], over(place / held.len()))]
}

/// How far along each step is that is crossed on the way.
pub(super) fn crossed(from: f64, to: f64) -> Vec<f64> {
    let far = (to - from).abs();
    let (first, last) = if to > from {
        ((from + REACH).floor() + 1.0, (to + REACH).floor())
    } else {
        ((to - REACH).ceil(), (from - REACH).ceil() - 1.0)
    };
    let mut steps = Vec::new();
    let mut step = first;
    while step <= last {
        steps.push((step - from).abs().min(far));
        step += 1.0;
    }
    if to < from {
        steps.reverse();
    }
    steps
}

/// A note that sounds: its voice's key, the strike it is of and how far over it.
struct Sounds {
    key: u64,
    struck: u64,
    over: f64,
}

#[derive(Default)]
struct Arpeggiator {
    clock: Clock,
    heard: Heard,
    /// The button on its Step.
    button: Gate,
    /// What is held where the steps have come to, which may be the middle of a tick.
    held: [Option<Held>; MOST],
    voices: Voices<u64>,
    sounding: Vec<Sounds>,
    /// How many notes it has played, which is what tells one from another.
    played: u64,
    /// How many steps of this chord.
    count: u64,
    /// How many steps of the clock until what sounds is let go of.
    left: f64,
    /// It was put on a step and played it, and the clock has not moved since.
    standing: bool,
    rng: Rng,
}

impl Arpeggiator {
    fn let_go(&mut self, at: f32, out: &mut Vec<Event>) {
        self.sounding.clear();
        self.voices.release_where(|_| true, at, out);
    }

    /// Bring what is held up to a moment of the tick.
    fn hold(&mut self, did: &mut std::vec::IntoIter<(usize, Did, f32)>, until: f32) {
        while did.as_slice().first().is_some_and(|(.., at)| *at <= until) {
            let Some((voice, did, _)) = did.next() else {
                return;
            };
            self.held[voice] = match did {
                Did::Down(held) => Some(held),
                Did::Up => None,
            };
        }
    }

    fn step(&mut self, (order, octaves): (&str, usize), at: f32, out: &mut Vec<Event>) {
        self.let_go(at, out);
        let held: Vec<Held> = self.held.iter().flatten().copied().collect();
        if held.is_empty() {
            self.count = 0;
            return;
        }
        for (note, over) in notes_at(&held, order, octaves, self.count, &mut self.rng) {
            self.played += 1;
            let key = self.played;
            let struck = note.struck;
            let note = Note::numbered(note.number + over, note.velocity);
            self.voices.press(key, note, at, out);
            self.sounding.push(Sounds { key, struck, over });
        }
        self.count += 1;
    }
}

impl CpuNode for Arpeggiator {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.rng.seed(id);
        let mut out = Vec::new();
        let mut did = self.heard.hear(id, ctx);
        // In the order they happened. A voice's own are in order already.
        did.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut did = did.into_iter();
        let order = ctx.option(id, ORDER).to_owned();
        let octaves = ctx.input(id, OCTAVES).round().clamp(1.0, 4.0) as usize;
        let how = (order.as_str(), octaves);
        let long = ctx.input(id, GATE_LENGTH).clamp(0.05, 1.0);
        let parts = ctx.option(id, RATE).parse().unwrap_or(16.0);
        let went = self.clock.read(id, ctx, parts);
        let mut steps = ctx.edges(id, STEP);
        if let Some(edge) = self.button.set(ctx.pressed(id, STEP)) {
            steps.insert(0, Event::now(edge));
        }
        for event in steps {
            self.hold(&mut did, event.at);
            if event.is_down() {
                self.step(how, event.at, &mut out);
                self.left = f64::INFINITY;
            } else {
                self.let_go(event.at, &mut out);
            }
        }
        // An event cabled into Step is the whole of the clock.
        if !ctx.connected(id, STEP) {
            match went {
                Went::Moved(from, to) => {
                    self.standing = false;
                    let far = (to - from).abs();
                    let seconds = |gone: f64| ctx.dt * (gone / far).clamp(0.0, 1.0) as f32;
                    let mut gone = 0.0;
                    for step in crossed(from, to) {
                        if self.left <= step - gone {
                            self.let_go(seconds(gone + self.left), &mut out);
                            self.left = f64::INFINITY;
                        }
                        self.hold(&mut did, seconds(step));
                        self.step(how, seconds(step), &mut out);
                        (gone, self.left) = (step, long);
                    }
                    if self.left <= far - gone {
                        self.let_go(seconds(gone + self.left), &mut out);
                        self.left = f64::INFINITY;
                    }
                    self.left -= far - gone;
                }
                Went::First(at) | Went::Jumped(at) => {
                    self.let_go(0.0, &mut out);
                    // Put on a step, it plays there at once, as a sequencer does.
                    if (at - at.round()).abs() <= REACH && Clock::is_driven(id, ctx) {
                        self.hold(&mut did, 0.0);
                        self.step(how, 0.0, &mut out);
                        (self.left, self.standing) = (long, true);
                    }
                }
                Went::Stood(_) => {
                    if !(self.standing && ctx.time.playing || self.button.is_down()) {
                        self.let_go(0.0, &mut out);
                    }
                }
            }
        }
        self.hold(&mut did, f32::INFINITY);
        if self.held.iter().all(Option::is_none) {
            self.count = 0;
        }
        // A wheel bends what sounds, for as long as its key is down.
        let notes = &self.heard.notes;
        let sounding = &self.sounding;
        self.voices.retune(|key| {
            let its = sounding.iter().find(|sounds| sounds.key == key)?;
            let mut held = notes.iter().flatten();
            let note = held.find(|note| note.struck == its.struck)?;
            Some(note.number + its.over)
        });
        publish(id, ctx, &self.voices, out);
    }
}

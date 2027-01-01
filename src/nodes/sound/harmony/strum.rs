// SPDX-License-Identifier: AGPL-3.0-or-later

//! Strum: the notes of a chord one after another, as a hand goes over strings.
//!
//! A chord is what is struck within [`TOGETHER`] of its first note. Each note of it is let go of as much later as it
//! came, so none is lost however short the chord is. A tune goes through as it came.

use super::{Did, Heard, INPUT, publish};
use crate::graph::NodeId;
use crate::graph::PortType::UniformNumber;
use crate::nodes::voices::{MOST, Note, Voices};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Family, InputDef, NodeDef, OptionDef, OptionKind,
    TickContext, noterow,
};

const TIME: &str = "time";
const WAY: &str = "way";

/// How many seconds apart two fingers of one hand may come down.
const TOGETHER: f64 = 0.04;

pub static DEF: NodeDef = NodeDef {
    slug: "strum",
    category: Category::Sound,
    family: Some(Family::Notes),
    icon: "🎏",
    label: "Strum",
    tooltip: "Spreads a chord out, as a hand does over strings. Time is from one note to the next: \
              0.02 is a quick strum and 0.2 a slow roll. Up begins at the lowest note, Down at the \
              highest, and Alternate takes turns. Single notes go through as you play them.",
    inputs: &[
        INPUT,
        InputDef {
            key: TIME,
            label: "Time",
            ty: UniformNumber,
            control: Control::num(0.04, 0.0, 0.5, 0.001, "s"),
        },
    ],
    options: &[OptionDef {
        key: WAY,
        label: "Direction",
        default: "up",
        choices: &[("up", "Up"), ("down", "Down"), ("alternate", "Alternate")],
        kind: OptionKind::Runtime,
        ..OptionDef::EMPTY
    }],
    outputs: noterow::OUTPUTS,
    cpu: Some(CpuDef {
        create: || Box::new(Strum::default()),
        integrates: true,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// A note that is to come or to go.
#[derive(Clone, Copy)]
struct Waits {
    /// Seconds from the start of the tick.
    until: f64,
    key: u64,
    /// None lets go of it.
    note: Option<Note>,
}

/// What a voice of what comes in is played as.
#[derive(Clone, Copy)]
struct Played {
    key: u64,
    /// How much later than it came.
    late: f64,
}

#[derive(Default)]
struct Strum {
    heard: Heard,
    voices: Voices<u64>,
    waits: Vec<Waits>,
    played: [Option<Played>; MOST],
    /// Tells one note from another.
    keys: u64,
    /// How long ago the chord began, and how many notes of it there have been.
    since: Option<f64>,
    many: u32,
    /// How many chords, for the turns that Alternate takes.
    chords: u64,
}

impl Strum {
    /// Whether a note at `at` begins a chord, which it then has.
    fn begins(&mut self, at: f64) -> bool {
        let begins = self.since.is_none_or(|since| at + since > TOGETHER);
        if begins {
            (self.since, self.many) = (Some(-at), 0);
            self.chords += 1;
        }
        begins
    }
}

impl CpuNode for Strum {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        // With the show paused no time goes by, and a hand still plays.
        let apart = if ctx.time.playing {
            ctx.input(id, TIME).max(0.0)
        } else {
            0.0
        };
        let way = ctx.option(id, WAY).to_owned();
        let mut did = self.heard.hear(id, ctx);
        did.sort_by(|a, b| a.2.total_cmp(&b.2));
        while !did.is_empty() {
            // What came at one moment is put in order, and what goes at it goes first.
            let at = did[0].2;
            let same = did.iter().take_while(|d| d.2 <= at).count();
            let now: Vec<_> = did.drain(..same).collect();
            let at = f64::from(at);
            let mut downs = Vec::new();
            for (voice, did, _) in now {
                if let Some(Played { key, late }) = self.played[voice].take() {
                    let until = at + late;
                    let note = None;
                    self.waits.push(Waits { until, key, note });
                }
                if let Did::Down(held) = did {
                    downs.retain(|(v, _)| *v != voice);
                    downs.push((voice, held));
                }
            }
            if downs.is_empty() {
                continue;
            }
            self.begins(at);
            let is_down = match way.as_str() {
                "down" => true,
                "alternate" => self.chords.is_multiple_of(2),
                _ => false,
            };
            downs.sort_by(|(_, a), (_, b)| a.number.total_cmp(&b.number));
            if is_down {
                downs.reverse();
            }
            for (voice, held) in downs {
                let begun = -self.since.unwrap_or(0.0);
                let until = (begun + f64::from(self.many) * apart).max(at);
                self.many += 1;
                self.keys += 1;
                let key = self.keys;
                let late = until - at;
                self.played[voice] = Some(Played { key, late });
                let note = Some(Note::numbered(held.number, held.velocity));
                self.waits.push(Waits { until, key, note });
            }
        }
        // In order, and those of one moment as they were put there.
        self.waits.sort_by(|a, b| a.until.total_cmp(&b.until));
        let dt = f64::from(ctx.dt);
        let mut out = Vec::new();
        let all = std::mem::take(&mut self.waits);
        for wait in all {
            if ctx.time.playing && wait.until >= dt && wait.until > 0.0 {
                let until = wait.until - dt;
                self.waits.push(Waits { until, ..wait });
                continue;
            }
            let at = wait.until.min(dt) as f32;
            match wait.note {
                Some(note) => {
                    self.voices.press(wait.key, note, at, &mut out);
                }
                None => self.voices.release(wait.key, at, &mut out),
            }
        }
        self.since = self.since.map(|since| since + dt);
        // A wheel bends what sounds, for as long as its key is down.
        let (played, notes) = (&self.played, &self.heard.notes);
        self.voices.retune(|key| {
            let is = |p: &Option<Played>| p.is_some_and(|p| p.key == key);
            let voice = played.iter().position(is)?;
            notes[voice].map(|note| note.number)
        });
        publish(id, ctx, &self.voices, out);
    }
}

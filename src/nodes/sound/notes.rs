// SPDX-License-Identifier: AGPL-3.0-or-later

//! Notes: a keyboard, a voice a note.
//!
//! **Notes is the whole of it down one cable**, for a node that is played, as the FM Synth is
//! ([`crate::graph::NOTES`]).
//!
//! Its four lists go side by side, an item a voice, so what they are cabled into is played with as
//! many notes at once as there are voices. Which note gets which is [`Voices`]'.
//!
//! **A note is where it was struck.** The keyboard's own thread says when each key moved, so two
//! keys struck between two frames are heard as far apart as they were struck.
//!
//! The sustain pedal holds the notes that are let go of while it is down, and the bend wheel moves
//! them all.
//!
//! What is held is asked of the keyboards on every tick, so a note never hangs: not when the
//! keyboard is pulled out, and not when the key came up while the node was asleep.

use crate::graph::NodeId;
use crate::graph::PortType::{ListAction, ListNumber};
use crate::midi::{Did, Hand, Key};
use crate::nodes::voices::{Note, Voices};
use crate::nodes::{
    Category, CpuDef, CpuNode, NodeDef, OptionDef, OptionKind, OutputDef, OutputKind, Region,
    TickContext,
};

const fn list(key: &'static str, label: &'static str) -> OutputDef {
    OutputDef {
        key,
        label,
        ty: ListNumber,
        kind: OutputKind::List,
        ..OutputDef::EMPTY
    }
}

const COUNTS: &[(&str, &str)] = &[
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
    ("5", "5"),
    ("6", "6"),
    ("7", "7"),
    ("8", "8"),
    ("9", "9"),
    ("10", "10"),
    ("11", "11"),
    ("12", "12"),
    ("13", "13"),
    ("14", "14"),
    ("15", "15"),
    ("16", "16"),
];

const CHANNELS: &[(&str, &str)] = &[
    ("all", "All"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
    ("5", "5"),
    ("6", "6"),
    ("7", "7"),
    ("8", "8"),
    ("9", "9"),
    ("10", "10"),
    ("11", "11"),
    ("12", "12"),
    ("13", "13"),
    ("14", "14"),
    ("15", "15"),
    ("16", "16"),
];

pub static DEF: NodeDef = NodeDef {
    slug: "notes",
    category: Category::Sound,
    icon: "🎶",
    label: "Notes",
    tooltip: "Plays a patch from a MIDI keyboard, several notes at once. Cable Notes into a \
              synth. In a patch of your own, cable Pitch into a Tone and Gate into an Envelope. Each note has a voice, with its own envelope and \
              filter. Past the last voice, a new note takes that of the oldest. Note is the \
              number of the key, where 69 is A at 440 Hz. The sustain pedal holds notes, \
              and the pitch wheel bends them all by up to 2 semitones. Turn keyboards on in the MIDI window.",
    outputs: &[
        OutputDef {
            key: "notes",
            label: "Notes",
            ty: crate::graph::PortType::Notes,
            kind: OutputKind::Notes,
            ..OutputDef::EMPTY
        },
        list("pitch", "Pitch (Hz)"),
        list("note", "Note"),
        list("velocity", "Velocity"),
        OutputDef {
            key: "gate",
            label: "Gate",
            ty: ListAction,
            kind: OutputKind::Action,
            ..OutputDef::EMPTY
        },
    ],
    options: &[
        OptionDef {
            key: "voices",
            label: "Voices",
            default: "8",
            choices: COUNTS,
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "channel",
            label: "Channel",
            default: "all",
            choices: CHANNELS,
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
    ],
    regions: &[Region::Status],
    cpu: Some(CpuDef {
        create: || Box::new(Notes::default()),
        integrates: false,
        live: true,
    }),
    ..NodeDef::EMPTY
};

struct Notes {
    voices: Voices<Key>,
}

impl Default for Notes {
    fn default() -> Self {
        Self {
            voices: Voices::new(1),
        }
    }
}

impl CpuNode for Notes {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let count = ctx.option(id, "voices").parse().unwrap_or(8);
        // MIDI counts its channels from 0 and people count them from 1.
        let only = ctx.option(id, "channel").parse::<u8>().ok();
        let ours = |hand: Hand| only.is_none_or(|channel| hand.channel + 1 == channel);
        let mut out = Vec::new();
        let mut bend = 0.0;
        self.voices.resize(count, 0.0, &mut out);
        if let Some(keys) = ctx.keys() {
            let now = std::time::Instant::now();
            for moved in &keys.moved {
                let at = moved.at.map_or(0.0, |at| {
                    let age = now.saturating_duration_since(at).as_secs_f32();
                    (ctx.dt - age).clamp(0.0, ctx.dt)
                });
                match moved.did {
                    Did::Down { key, velocity } if ours(key.hand()) => {
                        let velocity = f64::from(velocity) / 127.0;
                        let note = Note::numbered(f64::from(key.note), velocity);
                        self.voices.press(key, note, at, &mut out);
                    }
                    Did::Up { key, stays: true } => self.voices.stay(key),
                    Did::Up { key, .. } => self.voices.release(key, at, &mut out),
                    Did::Lifted(hand) => {
                        self.voices.lift(|key| key.hand() == hand, at, &mut out);
                    }
                    Did::Down { .. } => {}
                }
            }
            let held = |key: Key| ours(key.hand()) && keys.holds(key);
            self.voices
                .release_where(|key| !held(key), ctx.dt, &mut out);
            bend = keys.bend(ours);
        }
        for event in out {
            ctx.fire_event(id, "gate", event);
        }
        // A wheel bends every voice, those that ring on too. A number goes in a line over the tick,
        // so it is a glide however the wheel is turned.
        let bent = |n: Note| Note::numbered(n.number + bend, n.velocity);
        ctx.publish_list(id, "pitch", self.voices.notes().map(|n| bent(n).pitch));
        ctx.publish_list(id, "note", self.voices.notes().map(|n| bent(n).number));
        ctx.publish_list(id, "velocity", self.voices.notes().map(|n| n.velocity));
        ctx.publish_events(id, "gate", self.voices.down());
    }

    fn status(&self) -> Option<String> {
        let held = self.voices.down().filter(|down| *down).count();
        Some(format!("{held} of {} voices held", self.voices.count()))
    }
}

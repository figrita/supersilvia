// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node a note row of a timeline is: the notes that sound where the timeline's playhead is, down
//! one cable into the patches.
//!
//! It is on the timeline's own workspace beside the [action rows](super::actionrow), on their terms.

use crate::graph::NodeId;
use crate::graph::PortType;
pub use crate::graph::{GATE, PITCH, VELOCITY};
use crate::nodes::action::Event;
use crate::nodes::cpu::Touch;
use crate::nodes::voices::{Note, Voices};
use crate::nodes::{
    Category, CpuDef, CpuNode, NodeDef, OutputDef, OutputKind, TickContext, ValueDef, ValueKind,
};
use crate::timeline::hits::Span;
use crate::timeline::notes::{NoteId, Said, Sounding, VELOCITY as PLAYED};

/// How long a key of the keyboard is held by hand after it was last said to be, in seconds.
const HELD: f32 = 0.25;

/// The key its [`Notes`](crate::timeline::notes::Notes) are held under, and of the port that is all it
/// plays.
pub const NOTES: &str = "notes";

/// All that comes out of what plays notes. The three lists they are go with it
/// ([`crate::graph::NOTES`]).
pub const OUTPUTS: &[OutputDef] = &[OutputDef {
    key: NOTES,
    label: "Notes",
    ty: PortType::Notes,
    kind: OutputKind::Notes,
    ..OutputDef::EMPTY
}];

pub static DEF: NodeDef = NodeDef {
    slug: "noterow",
    category: Category::Control,
    icon: "🎼",
    label: "Note Row",
    tooltip: "Plays its notes as a timeline goes over them.",
    outputs: OUTPUTS,
    values: &[ValueDef {
        key: NOTES,
        label: "",
        kind: ValueKind::Notes,
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Row::default()),
        live: false,
        integrates: true,
    }),
    offered: || false,
    ..NodeDef::EMPTY
};

/// What a voice is held by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum By {
    Note(NoteId),
    /// A key of the keyboard beside the notes.
    Key(u8),
}

#[derive(Default)]
struct Row {
    sounding: Vec<Sounding>,
    /// It stood still on the last tick, and let go of what sounded.
    stood: bool,
    voices: Voices<By>,
    hand: Hand,
}

/// The key a hand has down of the keyboard beside the notes, and how long ago it was last said.
#[derive(Debug, Default)]
pub struct Hand(Option<(u8, f32)>);

impl Hand {
    /// A key is down for as long as it goes on being said, so nothing that happens to what says it
    /// leaves it down.
    pub fn play(
        &mut self,
        id: NodeId,
        ctx: &TickContext<'_>,
        voices: &mut Voices<By>,
        out: &mut Vec<Event>,
    ) {
        let mut said = ctx.touches(id).iter().filter_map(|touch| match touch {
            Touch::Key(key) => Some(*key),
            _ => None,
        });
        let was = self.0;
        self.0 = match said.next_back() {
            Some(key) => Some((key, 0.0)),
            None => was.map(|(key, ago)| (key, ago + ctx.dt)),
        };
        self.0 = self.0.filter(|(_, ago)| *ago <= HELD);
        let (was, is) = (was.map(|w| w.0), self.0.map(|w| w.0));
        if was != is {
            if let Some(key) = was {
                voices.release(By::Key(key), 0.0, out);
            }
            if let Some(key) = is {
                let note = Note::numbered(f64::from(key), f64::from(PLAYED));
                voices.press(By::Key(key), note, 0.0, out);
            }
        }
    }
}

/// Give the voices what the notes said, each `at` so many seconds into the tick, and the graph what
/// the voices have.
pub fn publish(
    id: NodeId,
    ctx: &mut TickContext<'_>,
    voices: &mut Voices<By>,
    said: Vec<(Said, f64)>,
    mut out: Vec<Event>,
) {
    for (what, at) in said {
        let at = at as f32;
        match what {
            Said::On { id, key, velocity } => {
                let note = Note::numbered(f64::from(key), f64::from(velocity));
                voices.press(By::Note(id), note, at, &mut out);
            }
            Said::Off(on) => voices.release(By::Note(on.id), at, &mut out),
        }
    }
    for event in out {
        ctx.fire_event(id, GATE, event);
    }
    ctx.publish_events(id, GATE, voices.down());
    ctx.publish_list(id, PITCH, voices.notes().map(|note| note.pitch));
    ctx.publish_list(id, VELOCITY, voices.notes().map(|note| note.velocity));
}

impl CpuNode for Row {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let (mut said, mut out) = (Vec::new(), Vec::new());
        let cue = ctx.cue();
        if let Some(row) = ctx.node(id).and_then(|n| n.notes()) {
            for span in &cue.spans {
                // Gone on from the middle of a note, it sounds again, as where a jump lands there.
                let lands = span.lands || std::mem::take(&mut self.stood);
                let span = Span { lands, ..*span };
                row.play(&span, &mut self.sounding, |what, at| said.push((what, at)));
            }
        }
        // Stopped, or no row any more: nothing sounds of what does not play.
        if !cue.head.playing {
            self.stood = true;
            let at = cue.ended().unwrap_or(0.0);
            let left = self.sounding.drain(..);
            said.extend(left.map(|on| (Said::Off(on), at)));
        }
        self.hand.play(id, ctx, &mut self.voices, &mut out);
        publish(id, ctx, &mut self.voices, said, out);
    }
}

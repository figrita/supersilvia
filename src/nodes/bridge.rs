// SPDX-License-Identifier: AGPL-3.0-or-later

//! The castings a cable can be carried by: silvia's `js/typeConversions.js`, as a table.
//!
//! A cable dropped on a port it cannot land on offers the ways of *casting* it to what that
//! port takes — a color read as its luminosity, a number painted as a gray. The table below
//! is that list, and it is **curated**: each row is a casting a hand would ask for, named for
//! what it does rather than for the node that does it, with silvia's own labels and icons.
//!
//! It is written out rather than queried out of the registry. A query — every node with an
//! input the source feeds and an output of the target's type — is the same menu as *insert any
//! node that happens to fit*, which is an inline patchbay: fifteen rows for a color onto a
//! varying number, every measurement there is for a color onto a uniform number, and a new
//! row the day any node lands. silvia offers twelve rows in total, across the two pairs it
//! has, and that is the point of the gesture: a handful of sensible castings, chosen, at the
//! port. See docs/decisions.md, "The conversion menu is a curated table".
//!
//! What a row can do is a little more than a node with a cable on each side: `inputs` is a
//! list, so *Grayscale* fans one number into an `rgba`'s red, green and blue — silvia's
//! `float-to-color` closure, which no pairing of one input with one output could express.
//!
//! The menu that shows these is `ui/bridge.rs`; `can_bridge` below is the port state it draws.

use crate::graph::{Graph, PortDef, PortRef, PortType};
use crate::nodes::solids::render::RENDER;
use crate::nodes::sound::{
    computerbass, cozytones, envelope, fmsynth, gatestonotes, lastnote, listen, notestogates,
    organ, polymini, tone,
};
use crate::nodes::{
    NodeDef, adsr, crossing, decompose, format, list, plot, ramp, rgba, tap, text, triggeredcolor,
    triggeredrandom, written,
};

/// One casting: the node that performs it, the input or inputs the cable fans out to, the
/// output that carries on to the target, and the name the row wears.
#[derive(Clone, Copy)]
pub struct Bridge {
    /// What the row says. The casting's name, not the node's: *Red Channel* rather than
    /// *Channel Splitter · R*, since the row is an answer to "what should this become?".
    pub label: &'static str,
    /// The row's own icon, which for most rows is the node's and for a channel is the
    /// channel's.
    pub icon: &'static str,
    pub def: &'static NodeDef,
    /// The inputs the source feeds. More than one is a fan-out: the same cable lands on each,
    /// which is how a number becomes a gray.
    pub inputs: &'static [&'static str],
    /// The output that connects to the target.
    pub output: &'static str,
    /// Options the node lands with, by key: which of Reduce's readings a row is. Empty where
    /// the node's defaults are the casting.
    pub options: &'static [(&'static str, &'static str)],
}

/// One row of a table, with the options it sets after the output where it sets any.
macro_rules! cast {
    ($label:literal, $icon:literal, $def:expr, [$($input:literal),+] => $output:literal
     $(, $key:literal = $value:literal)*) => {
        Bridge {
            label: $label,
            icon: $icon,
            def: &$def,
            inputs: &[$($input),+],
            output: $output,
            options: &[$(($key, $value)),*],
        }
    };
}

/// A color onto a varying number: silvia's `color-to-float`, whole. Four readings of the
/// color and its four channels — not the eleven `Convert` nodes, of which *Value*, *Chroma*
/// and the rest are reductions a hand asks for by name in the Nodes menu rather than castings
/// it wants offered on a drag.
static COLOR_TO_FRAGMENT: &[Bridge] = &[
    cast!("Luminosity", "🕯", decompose::LUMINOSITY, ["input"] => "output"),
    cast!("Lightness", "🪶", decompose::LIGHTNESS, ["input"] => "output"),
    cast!("Hue", "🎨", decompose::HUE, ["input"] => "output"),
    cast!("Saturation", "🌈", decompose::SATURATION, ["input"] => "output"),
    cast!("Red Channel", "🔴", decompose::CHANNELSPLITTER, ["input"] => "r"),
    cast!("Green Channel", "🟢", decompose::CHANNELSPLITTER, ["input"] => "g"),
    cast!("Blue Channel", "🔵", decompose::CHANNELSPLITTER, ["input"] => "b"),
    cast!("Alpha Channel", "🌫", decompose::CHANNELSPLITTER, ["input"] => "a"),
];

/// A number onto a color, and a list of them onto a list of colors: silvia's `float-to-color`. One
/// `rgba` each time, and which of its inputs the cable lands on is the whole difference: *Grayscale*
/// takes three of them. The alpha is left at its default, which is opaque. What it gives is as many
/// as what comes in.
static NUMBER_TO_COLOR: &[Bridge] = &[
    cast!("Grayscale", "⬜", rgba::DEF, ["r", "g", "b"] => "output"),
    cast!("Red Only", "🔴", rgba::DEF, ["r"] => "output"),
    cast!("Green Only", "🟢", rgba::DEF, ["g"] => "output"),
    cast!("Blue Only", "🔵", rgba::DEF, ["b"] => "output"),
];

/// A number or a field onto a picture: the same, and a walk through a list of colors.
static NUMBER_TO_PICTURE: &[Bridge] = &[
    cast!("Grayscale", "⬜", rgba::DEF, ["r", "g", "b"] => "output"),
    cast!("Color Ramp", "🎢", ramp::DEF, ["t"] => "output"),
    cast!("Red Only", "🔴", rgba::DEF, ["r"] => "output"),
    cast!("Green Only", "🟢", rgba::DEF, ["g"] => "output"),
    cast!("Blue Only", "🔵", rgba::DEF, ["b"] => "output"),
];

/// A color list onto a picture: the colors a ramp walks through.
static COLORS_TO_PICTURE: &[Bridge] =
    &[cast!("Color Ramp", "🎢", ramp::DEF, ["colors"] => "output")];

/// One color, or one of a list, onto a number: the readings a picture gives a field, with no trip to
/// the GPU. It has no brightest and no darkest, being one.
static ONE_COLOR_TO_NUMBER: &[Bridge] = &[
    cast!("Luminosity", "🕯", list::PICK_COLOR, ["colors"] => "luminosity"),
    cast!("Lightness", "🪶", list::PICK_COLOR, ["colors"] => "lightness"),
    cast!("Hue", "🎨", list::PICK_COLOR, ["colors"] => "hue"),
    cast!("Saturation", "🌈", list::PICK_COLOR, ["colors"] => "saturation"),
    cast!("Red Channel", "🔴", list::PICK_COLOR, ["colors"] => "red"),
    cast!("Green Channel", "🟢", list::PICK_COLOR, ["colors"] => "green"),
    cast!("Blue Channel", "🔵", list::PICK_COLOR, ["colors"] => "blue"),
    cast!("Alpha Channel", "🌫", list::PICK_COLOR, ["colors"] => "alpha"),
];

/// A list of colors onto what takes a list of numbers: the same readings, of every one.
static COLORS_TO_LIST: &[Bridge] = &[
    cast!("Luminosity", "🕯", list::SPLIT_COLORS, ["colors"] => "luminosity"),
    cast!("Lightness", "🪶", list::SPLIT_COLORS, ["colors"] => "lightness"),
    cast!("Hue", "🎨", list::SPLIT_COLORS, ["colors"] => "hue"),
    cast!("Saturation", "🌈", list::SPLIT_COLORS, ["colors"] => "saturation"),
    cast!("Red Channel", "🔴", list::SPLIT_COLORS, ["colors"] => "red"),
    cast!("Green Channel", "🟢", list::SPLIT_COLORS, ["colors"] => "green"),
    cast!("Blue Channel", "🔵", list::SPLIT_COLORS, ["colors"] => "blue"),
    cast!("Alpha Channel", "🌫", list::SPLIT_COLORS, ["colors"] => "alpha"),
];

/// A list of colors onto one: an item of it.
static COLORS_TO_COLOR: &[Bridge] = &[cast!("Item", "👉", list::PICK_COLOR, ["colors"] => "color")];

/// A picture onto a uniform number, which silvia has no version of: its floats never came back
/// off the GPU. A reading of the whole frame, which is the `tap`'s three summaries of what it
/// measures, luminosity until the node's own picker says otherwise.
///
/// Three rows and not the twelve the registry can pair: the `tap`'s centroid is a position
/// rather than a casting of the color, and `sample` and `autoexposure` are nodes a hand
/// reaches for deliberately, with a point or a response time to set.
static COLOR_TO_UNIFORM: &[Bridge] = &[
    cast!("Average", "⚖", tap::DEF, ["input"] => "mean"),
    cast!("Brightest", "🔆", tap::DEF, ["input"] => "max"),
    cast!("Darkest", "🌑", tap::DEF, ["input"] => "min"),
];

/// A picture onto a uniform color: what color it is on average, which is the `tap`'s own
/// mean color.
///
/// One row, not three. *Brightest* and *Darkest* are extremes of a chosen quantity, and the
/// extreme of a quantity is a number; there is no pixel a tap keeps to hand back as *the
/// darkest color*, and inventing one out of three separate channel minima would be a color
/// that was never in the picture.
static COLOR_TO_UNIFORM_COLOR: &[Bridge] =
    &[cast!("Mean Color", "⚖", tap::DEF, ["input"] => "color")];

/// A varying number onto a uniform number: the same three summaries, through the `tap`'s
/// sidechain, which measures the field it is handed rather than the picture passing through
/// it.
static FRAGMENT_TO_UNIFORM: &[Bridge] = &[
    cast!("Average", "⚖", tap::DEF, ["number"] => "mean"),
    cast!("Highest", "🔆", tap::DEF, ["number"] => "max"),
    cast!("Lowest", "🌑", tap::DEF, ["number"] => "min"),
];

/// A number list onto a number: an item out of it, a reading of all of it, or how many there
/// are. A list never lands on a one-value input by itself, so this is how one gets there. One
/// row for an item, not a First Item beside an Item…: both would land the same Get, whose
/// Index starts at the first. The readings are one Reduce each, landed with its mode set.
static LIST_TO_NUMBER: &[Bridge] = &[
    cast!("Item", "👉", list::GET, ["list"] => "item"),
    cast!("Average", "⚖", list::REDUCE, ["list"] => "value", "mode" = "mean"),
    cast!("Highest", "🔆", list::REDUCE, ["list"] => "value", "mode" = "max"),
    cast!("Lowest", "🌑", list::REDUCE, ["list"] => "value", "mode" = "min"),
    cast!("Sum", "➕", list::REDUCE, ["list"] => "value", "mode" = "sum"),
    cast!("Count", "📏", list::LENGTH, ["list"] => "count"),
];

/// A number list onto a picture: a line through its items.
static LIST_TO_COLOR: &[Bridge] = &[cast!("Plot", "🧵", plot::DEF, ["list"] => "color")];

/// A solid onto a field: where it is.
static SOLID_TO_NUMBER: &[Bridge] = &[cast!("Mask", "🎥", RENDER, ["solid"] => "mask")];

/// Text onto a picture: the words, written.
static TEXT_TO_COLOR: &[Bridge] = &[cast!("Text", "✏", text::DEF, ["words"] => "output")];

/// A solid onto a picture: what turns the one into the other, and the only node that does.
static SOLID_TO_COLOR: &[Bridge] = &[cast!("Render 3D", "🎥", RENDER, ["solid"] => "output")];

/// A number onto text: written into a template that starts as the number and nothing else.
static NUMBER_TO_TEXT: &[Bridge] = &[cast!("Format", "🏷", format::DEF, ["a"] => "text")];

/// A list onto text: its items, written down.
static LIST_TO_TEXT: &[Bridge] =
    &[cast!("List to Text", "🍢", written::LIST_TO_TEXT, ["list"] => "text")];

/// Text onto a number, or onto a list: the numbers there are in it.
static TEXT_TO_NUMBER: &[Bridge] =
    &[cast!("Read Number", "🧐", written::READ_NUMBERS, ["words"] => "number")];
static TEXT_TO_LIST: &[Bridge] =
    &[cast!("Read Numbers", "🧐", written::READ_NUMBERS, ["words"] => "numbers")];

/// A number onto a button, and a list onto a list of them: an event as it crosses a level.
static NUMBER_TO_ACTION: &[Bridge] = &[
    cast!("When Above", "🪤", crossing::DEF, ["input"] => "above"),
    cast!("When Below", "🪤", crossing::DEF, ["input"] => "below"),
];

/// A sound onto a number: how loud it is or one of its three bands, a frame at a time. Every way out
/// of a sound is a Listen, since a sound is thousands of numbers a frame and a frame takes one.
static SOUND_TO_NUMBER: &[Bridge] = &[
    cast!("Loudness", "📢", listen::DEF, ["input"] => "level"),
    cast!("Peak", "🔆", listen::DEF, ["input"] => "peak"),
    cast!("Bass", "🔴", listen::DEF, ["input"] => "bass"),
    cast!("Mid", "🟢", listen::DEF, ["input"] => "mid"),
    cast!("High", "🔵", listen::DEF, ["input"] => "high"),
];

/// A sound onto a list: its wave, or how much there is of each pitch.
static SOUND_TO_LIST: &[Bridge] = &[
    cast!("Waveform", "〰", listen::DEF, ["input"] => "waveform"),
    cast!("Spectrum", "📊", listen::DEF, ["input"] => "spectrum"),
];

/// A sound onto an action: an event as it gets louder than a level.
static SOUND_TO_ACTION: &[Bridge] =
    &[cast!("When It Sounds", "📢", listen::DEF, ["input"] => "volumeEvent")];

/// A sound onto a picture: its wave, drawn.
static SOUND_TO_COLOR: &[Bridge] =
    &[cast!("Oscilloscope", "〰", listen::DEF, ["input"] => "oscilloscope")];

/// An action onto a number: a level that rises as it goes down and falls as it comes up, or another
/// number each time.
static ACTION_TO_NUMBER: &[Bridge] = &[
    cast!("Envelope", "✉", adsr::DEF, ["gate"] => "value"),
    cast!("Random", "🎰", triggeredrandom::DEF, ["trigger"] => "value"),
];

/// An action onto a color: another one each time.
static ACTION_TO_COLOR: &[Bridge] =
    &[cast!("Random Color", "🚦", triggeredcolor::DEF, ["trigger"] => "color")];

/// An action onto a knob that a sound can move: the same two, with the envelope made at every sample.
static ACTION_TO_KNOB: &[Bridge] = &[
    cast!("Envelope", "💌", envelope::DEF, ["gate"] => "sound"),
    cast!("Random", "🎰", triggeredrandom::DEF, ["trigger"] => "value"),
];

/// Notes onto what takes a number for each: one of the lists they are.
static NOTES_TO_LIST: &[Bridge] = &[
    cast!("Pitch", "🎵", notestogates::DEF, ["notes"] => "pitch"),
    cast!("Key Number", "🎹", notestogates::DEF, ["notes"] => "note"),
    cast!("Velocity", "🔨", notestogates::DEF, ["notes"] => "velocity"),
];

/// Notes onto what takes one number, or text: the last that was struck.
static NOTES_TO_NUMBER: &[Bridge] = &[
    cast!("Pitch", "🎵", lastnote::DEF, ["notes"] => "pitch"),
    cast!("Key Number", "🎹", lastnote::DEF, ["notes"] => "note"),
    cast!("Velocity", "🔨", lastnote::DEF, ["notes"] => "velocity"),
];
static NOTES_TO_TEXT: &[Bridge] = &[cast!("Note Name", "🎷", lastnote::DEF, ["notes"] => "name")];

/// A button onto notes: what it plays.
static ACTION_TO_NOTES: &[Bridge] =
    &[cast!("Play a Note", "🪗", gatestonotes::DEF, ["play"] => "notes")];

/// A number onto notes: the pitch of what its button plays.
static NUMBER_TO_NOTES: &[Bridge] =
    &[cast!("As Pitch", "🪗", gatestonotes::DEF, ["hz"] => "notes")];

/// Onto an input of sounds alone, what is heard: a number as how high a tone is, a list as a chord,
/// and an event or notes as what a synth plays.
static NUMBER_TO_SOUND: &[Bridge] = &[cast!("Tone", "🎺", tone::DEF, ["pitch"] => "sound")];
static ACTION_TO_SOUND: &[Bridge] = &[
    cast!("Poly Mini", "🚗", polymini::DEF, ["gate"] => "sound"),
    cast!("FM Synth", "🔔", fmsynth::DEF, ["gate"] => "sound"),
    cast!("Cozy Tones", "🛋", cozytones::DEF, ["gate"] => "sound"),
    cast!("Drawbar Organ", "🗝", organ::DEF, ["gate"] => "sound"),
];
static NOTES_TO_SOUND: &[Bridge] = &[
    cast!("Poly Mini", "🚗", polymini::DEF, ["notes"] => "sound"),
    cast!("FM Synth", "🔔", fmsynth::DEF, ["notes"] => "sound"),
    cast!("Cozy Tones", "🛋", cozytones::DEF, ["notes"] => "sound"),
    cast!("Drawbar Organ", "🗝", organ::DEF, ["notes"] => "sound"),
    cast!("Computer Bass", "🍋", computerbass::DEF, ["notes"] => "sound"),
];

/// Notes onto a button: down for as long as each is held.
static NOTES_TO_ACTION: &[Bridge] = &[cast!("Gate", "🧩", notestogates::DEF, ["notes"] => "gate")];

/// The castings offered for a cable of type `from` released on this input.
///
/// Three rules make the table. A cable that lands has nothing to cast. One of the input's own family
/// that is too much for it chooses a reading: an item, an average, how loud. One of another family
/// goes through the node that turns the one into the other, where there is one a hand would ask for.
/// A pair that would take two nodes, or that means nothing, is empty: a list onto one color, a
/// picture onto a sound, words onto a button.
pub fn bridges(from: PortType, to: &PortDef) -> &'static [Bridge] {
    use PortType::{
        Action, ListAction, ListColor, ListNumber, Notes, Solid, SoundNumber, Text, UniformColor,
        UniformNumber, VaryingColor, VaryingNumber,
    };
    if to.takes(from) {
        return &[];
    }
    if to.sound_only {
        return match from {
            UniformNumber | ListNumber => NUMBER_TO_SOUND,
            Action | ListAction => ACTION_TO_SOUND,
            Notes => NOTES_TO_SOUND,
            _ => &[],
        };
    }
    // Most lists are for what takes one, whatever else it takes.
    let list = to.takes(ListNumber);
    match (from, to.ty) {
        // A field goes in whatever else does.
        (VaryingColor, VaryingNumber) => COLOR_TO_FRAGMENT,
        (VaryingColor, UniformNumber | ListNumber | SoundNumber) => COLOR_TO_UNIFORM,
        (VaryingColor, UniformColor | ListColor) => COLOR_TO_UNIFORM_COLOR,
        (ListColor, UniformNumber | ListNumber | SoundNumber | VaryingNumber) if list => {
            COLORS_TO_LIST
        }
        (UniformColor | ListColor, UniformNumber | ListNumber | SoundNumber | VaryingNumber) => {
            ONE_COLOR_TO_NUMBER
        }
        (ListColor, UniformColor) => COLORS_TO_COLOR,
        (ListColor, VaryingColor) => COLORS_TO_PICTURE,
        (VaryingNumber, UniformNumber | ListNumber | SoundNumber) => FRAGMENT_TO_UNIFORM,
        (VaryingNumber | UniformNumber, VaryingColor) => NUMBER_TO_PICTURE,
        (UniformNumber, UniformColor | ListColor) | (ListNumber, ListColor) => NUMBER_TO_COLOR,
        (UniformNumber | ListNumber, Action | ListAction) => NUMBER_TO_ACTION,
        (UniformNumber, Text) => NUMBER_TO_TEXT,
        (UniformNumber | ListNumber, Notes) => NUMBER_TO_NOTES,
        (ListNumber, UniformNumber | VaryingNumber) => LIST_TO_NUMBER,
        (ListNumber, VaryingColor) => LIST_TO_COLOR,
        (ListNumber, Text) => LIST_TO_TEXT,
        (SoundNumber, UniformNumber | VaryingNumber) => SOUND_TO_NUMBER,
        (SoundNumber, ListNumber) => SOUND_TO_LIST,
        (SoundNumber, Action | ListAction) => SOUND_TO_ACTION,
        (SoundNumber, VaryingColor) => SOUND_TO_COLOR,
        (Action | ListAction, SoundNumber) => ACTION_TO_KNOB,
        (Action | ListAction, UniformNumber | ListNumber | VaryingNumber) => ACTION_TO_NUMBER,
        (Action | ListAction, UniformColor | ListColor | VaryingColor) => ACTION_TO_COLOR,
        (Action | ListAction, Notes) => ACTION_TO_NOTES,
        (Solid, VaryingNumber) => SOLID_TO_NUMBER,
        (Solid, VaryingColor) => SOLID_TO_COLOR,
        (Text, UniformNumber | ListNumber | SoundNumber | VaryingNumber) if list => TEXT_TO_LIST,
        (Text, UniformNumber | VaryingNumber) => TEXT_TO_NUMBER,
        (Text, VaryingColor) => TEXT_TO_COLOR,
        (Notes, UniformNumber | ListNumber | SoundNumber | VaryingNumber) if list => NOTES_TO_LIST,
        (Notes, UniformNumber | VaryingNumber) => NOTES_TO_NUMBER,
        (Notes, Action | ListAction) => NOTES_TO_ACTION,
        (Notes, Text) => NOTES_TO_TEXT,
        _ => &[],
    }
}

/// Can this cable be carried by a bridge node, and would a hand be offered one?
///
/// The third port state during a drag, and the whole of it, so `ui/` asks one question rather
/// than three. True when the graph refuses the cable **only** on type — a cycle or a
/// self-connection is a no and stays a no — when the table holds a casting for the pair,
/// and when a node between the two would not itself close a loop.
///
/// A pinned dual node's input is `UniformNumber`, so the pair is read there as it is anywhere
/// else: the rows offered are the `tap`'s, the same three a `slew`'s input gets, and every
/// one of them lands a uniform number on the port rather than the field that was refused.
///
/// It lives here rather than beside `Graph::can_connect` because the middle clause is a
/// question about nodes and `graph/` is topology: `nodes/` is the layer that can see both.
pub fn can_bridge(graph: &Graph, from: PortRef, to: PortRef) -> bool {
    can_bridge_within(graph, None, from, to)
}

/// [`can_bridge`], with the loop question answered from a cable drag's
/// [`Reach`](crate::graph::Reach) where it can be.
pub fn can_bridge_within(
    graph: &Graph,
    reach: Option<&crate::graph::Reach>,
    from: PortRef,
    to: PortRef,
) -> bool {
    let checked = match reach {
        Some(reach) => graph.can_connect_within(reach, from, to),
        None => graph.can_connect(from, to),
    };
    let Err(
        crate::graph::ConnectError::TypeMismatch { from: carried, .. }
        | crate::graph::ConnectError::ActionMismatch { from: carried, .. },
    ) = checked
    else {
        return false;
    };
    let input = graph.get(to.node).and_then(|n| n.input(to.key));
    if input.is_none_or(|input| bridges(carried, input).is_empty()) {
        return false;
    }
    // The bridge's second cable lands on `to`, carrying everything above `from` with it, so
    // the loop a plain cable would have closed is the loop a bridged one closes. Asked of
    // immediate edges, which is the question `can_connect` asks of a cable of its own.
    !graph.can_reach_within(reach, to.node, from.node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::REGISTRY;

    use crate::graph::PortType::{
        Action, ListAction, ListColor, ListNumber, Notes, Solid, SoundNumber, Text, UniformColor,
        UniformNumber, VaryingColor, VaryingNumber,
    };

    const TYPES: [PortType; 12] = [
        UniformNumber,
        ListNumber,
        SoundNumber,
        VaryingNumber,
        UniformColor,
        ListColor,
        VaryingColor,
        Action,
        ListAction,
        Solid,
        Text,
        Notes,
    ];

    fn labels(from: PortType, to: PortType) -> Vec<&'static str> {
        let rows = bridges(from, &PortDef::new("", to));
        rows.iter().map(|row| row.label).collect()
    }

    /// Every kind of input there is in the registry, and the first that is of it.
    fn inputs() -> Vec<(&'static str, PortDef)> {
        let mut kinds: Vec<(&'static str, PortDef)> = Vec::new();
        for def in REGISTRY {
            for port in def.port_defs().0 {
                // A dual input of a fresh node takes a list, and a sound where its node does.
                let port = PortDef {
                    takes_list: port.takes_list || port.dual,
                    takes_sound: port.dual && def.sounds(),
                    ..port
                };
                let same = |(_, kind): &(_, PortDef)| {
                    PortDef { key: "", ..*kind } == PortDef { key: "", ..port }
                };
                if !kinds.iter().any(same) {
                    kinds.push((def.slug, port));
                }
            }
        }
        kinds
    }

    /// Every row of every pair lands: its cable goes in the node it names, and what comes out of that
    /// goes in the input it was dropped on. Asked of the graph itself, since what a dual node gives is
    /// for the graph to say.
    #[test]
    fn every_row_lands() {
        use crate::nodes::add_to_graph;
        let zero = emath::Pos2::ZERO;
        for from in TYPES {
            // A node that gives it, whatever else it does. A list of colors is made only of a list.
            let gives = |def: &&&NodeDef| {
                let outputs = &def.port_defs().1;
                outputs.iter().any(|o| o.ty == from && !o.dual)
            };
            let source = REGISTRY.iter().find(gives).map_or("rgba", |def| def.slug);
            for (slug, input) in inputs() {
                for row in bridges(from, &input) {
                    let name = format!("{from:?} onto {slug}.{}: {}", input.key, row.label);
                    let mut graph = Graph::new();
                    let mut add = |slug| add_to_graph(&mut graph, slug, zero).unwrap();
                    let (a, node, b) = (add(source), add(row.def.slug), add(slug));
                    if from == ListColor {
                        let list = PortRef::new(add("list"), "list");
                        graph.connect(list, PortRef::new(a, "r")).unwrap();
                    }
                    let outputs = &graph.get(a).unwrap().outputs;
                    let key = outputs.iter().find(|o| o.ty == from).unwrap().key;
                    for into in row.inputs {
                        assert_ne!(*into, row.output, "{name}: one key, two ports");
                        let made = graph.connect(PortRef::new(a, key), PortRef::new(node, into));
                        assert_eq!(made, Ok(true), "{name}");
                    }
                    let to = PortRef::new(b, input.key);
                    let made = graph.connect(PortRef::new(node, row.output), to);
                    if made == Err(crate::graph::ConnectError::Inactive(to)) {
                        continue;
                    }
                    assert_eq!(made, Ok(true), "{name}");
                    for (key, value) in row.options {
                        assert!(crate::nodes::option_is_valid(row.def, key, value), "{name}");
                    }
                }
            }
        }
    }

    /// What there is no conversion for, in full, so that a pair is left out by choice.
    #[test]
    fn the_pairs_with_nothing_between_them_are_these() {
        let onto = |to| -> Vec<PortType> {
            let input = PortDef::new("", to);
            let none = |from: &PortType| !input.takes(*from) && bridges(*from, &input).is_empty();
            TYPES.into_iter().filter(none).collect()
        };
        for number in [UniformNumber, ListNumber, SoundNumber] {
            assert_eq!(onto(number), [Solid], "{number:?}");
        }
        assert_eq!(onto(VaryingNumber), []);
        let one = [ListNumber, SoundNumber, VaryingNumber, Solid, Text, Notes];
        assert_eq!(onto(UniformColor), one);
        assert_eq!(onto(ListColor), one[1..]);
        assert_eq!(onto(VaryingColor), [Notes]);
        let colors = [UniformColor, ListColor, VaryingColor];
        for event in [Action, ListAction] {
            let want = [&[VaryingNumber], &colors[..], &[Solid, Text]].concat();
            assert_eq!(onto(event), want, "{event:?}");
        }
        let fields = [&[SoundNumber, VaryingNumber], &colors[..]].concat();
        assert_eq!(onto(Notes), [&fields[..], &[Solid, Text]].concat());
        assert_eq!(
            onto(Text),
            [&fields[..], &[Action, ListAction, Solid]].concat()
        );
        // Nothing becomes a solid but by a node that is chosen for it.
        assert_eq!(onto(Solid).len(), TYPES.len() - 1);
    }

    /// An input of sounds alone is offered what is heard, and a picture nothing.
    #[test]
    fn onto_a_sound_goes_what_is_heard() {
        let sound = PortDef {
            sound_only: true,
            ..PortDef::new("", SoundNumber)
        };
        let labels = |from| -> Vec<_> { bridges(from, &sound).iter().map(|b| b.label).collect() };
        assert_eq!(labels(UniformNumber), ["Tone"]);
        assert_eq!(labels(ListNumber), ["Tone"]);
        for from in [Action, ListAction] {
            assert_eq!(
                labels(from),
                ["Poly Mini", "FM Synth", "Cozy Tones", "Drawbar Organ"]
            );
        }
        assert_eq!(
            labels(Notes),
            [
                "Poly Mini",
                "FM Synth",
                "Cozy Tones",
                "Drawbar Organ",
                "Computer Bass"
            ]
        );
        for from in [SoundNumber, VaryingNumber, VaryingColor, Solid, Text] {
            assert!(labels(from).is_empty(), "{from:?}");
        }
    }

    /// A list onto a number is an item of it, a reading of all of it or its count, onto a number and a
    /// field alike.
    #[test]
    fn a_list_onto_a_number_is_an_item_a_reading_or_a_count() {
        let want = ["Item", "Average", "Highest", "Lowest", "Sum", "Count"];
        for to in [UniformNumber, VaryingNumber] {
            assert_eq!(labels(ListNumber, to), want);
        }
    }

    /// One color gives the numbers a picture gives as a field, and so does a list of them.
    #[test]
    fn colors_give_the_same_numbers_however_many_they_are() {
        let field = labels(VaryingColor, VaryingNumber);
        for to in [UniformNumber, ListNumber, VaryingNumber] {
            assert_eq!(labels(UniformColor, to), field, "{to:?}");
            assert_eq!(labels(ListColor, to), field, "{to:?}");
        }
    }

    /// A color onto a field is silvia's own table: four readings and four channels.
    #[test]
    fn a_picture_onto_a_field_is_silvias_rows() {
        let want = [
            "Luminosity",
            "Lightness",
            "Hue",
            "Saturation",
            "Red Channel",
            "Green Channel",
            "Blue Channel",
            "Alpha Channel",
        ];
        assert_eq!(labels(VaryingColor, VaryingNumber), want);
    }

    /// A reading of a whole frame is the one node's whose job that is.
    #[test]
    fn a_number_is_read_out_of_a_picture_by_a_tap() {
        for (from, want) in [
            (VaryingColor, ["Average", "Brightest", "Darkest"]),
            (VaryingNumber, ["Average", "Highest", "Lowest"]),
        ] {
            assert_eq!(labels(from, UniformNumber), want, "{from:?}");
            assert_eq!(labels(from, ListNumber), want, "{from:?}");
        }
    }
}

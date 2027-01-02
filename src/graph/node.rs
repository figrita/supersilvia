// SPDX-License-Identifier: AGPL-3.0-or-later

//! A node instance. Pure data: no GPU, no egui, no code generation.

use crate::formula::Formula;
use crate::graph::port::PortDef;
use crate::graph::{NodeId, WorkspaceId};
use crate::nodes::{Frame, NodeDef};
use crate::timeline::automation::Automation;
use crate::timeline::hits::Hits;
use crate::timeline::notes::Notes;
use crate::timeline::tag::Of;
use crate::timeline::{RowId, Timeline};
use emath::Pos2;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

/// A control's current value. Colors are stored as linear 0..1 floats; the `#rrggbbaa` form
/// exists only at the file and node-definition boundary.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ControlValue {
    Float(f32),
    Color([f32; 4]),
}

/// What a number control's ends and quantum are on **this** node.
///
/// A definition declares a range for its kind; an instance may want a different one — a
/// speed that only ever wants 0.9 to 1.1 is unscrubbable across 0.1 to 50, and a MIDI fader
/// or a timeline lane needs to know where a parameter's ends are *here*. So the range is
/// document data beside the value, absent until something changes it.
///
/// It goes where it is put. What the definition declares is advice — printed in the range
/// editor's header and binding nothing — because a control whose ends can only ever narrow
/// cannot be pushed, and pushing a parameter past where its author expected is most of what
/// this is for. A non-finite end is refused; NaN is not a decision.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ControlRange {
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

/// One piece of state a node keeps for itself: not a port's value, and not a choice.
///
/// A node stores three kinds of thing, and silvia stores the same three. `controls` is what
/// an input port shows when nothing is plugged into it. `options` is a choice out of a list
/// the node declares. Some things are neither, and those are values. silvia's own registry
/// puts it plainly: *"serializable, user-controlled state that doesn't fit the standard
/// `input` or `options` model"*.
///
/// **What separates a value from an option is who draws it.**
///
/// An option's row is drawn by code shared by every node in the library. That code knows four
/// shapes: a select, a file button, a tick, a one-line field. Those four are all there will
/// ever be, which is what makes an option portable between nodes.
///
/// A value is drawn by the node's own code, so the shapes stay open: a two-column range
/// editor, a box of prose, a recorded curve, a painting, and later a pad and a step grid.
///
/// **A node has to declare each value up front**, through
/// [`ValueDef`](crate::nodes::ValueDef), which silvia's do not.
///
/// Two reasons. `ui/` is not allowed to check which node it is drawing, and that rule is what
/// keeps node-specific drawing out of a module every node shares. And undo, addressing and
/// the save file all need to know what a node holds without running it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Value {
    /// Free-running text. `note`'s whole reason to exist.
    Text(String),
    /// A curve a hand performed, oldest first: `automation`'s recording. The transport that
    /// made it is runtime state and is not here — see docs/cpu.md.
    Points(Vec<Point>),
    /// A grid of cells a hand lit, one string per lane, `x` for a lit cell, `-` for
    /// one tied to the cell before it, and `.` for an unlit one — `stepsequencer`'s pattern, in
    /// the notation every rhythm table uses. A lane shorter than the grid, or any other
    /// character, is unlit. A Computer Bass writes its line in letters of its own
    /// ([`crate::nodes::sound::computerbass::line`]).
    Cells(Vec<String>),
    /// A number control's ends and quantum on this instance, keyed by the input it belongs
    /// to rather than by a [`ValueDef`] — every number control can have one, so there is
    /// nothing for a definition to declare.
    Range(ControlRange),
    /// A picture a hand painted: `drawingcanvas`'s. The pixels in memory, and a picture file
    /// in the project's `assets/` on disk — see [`Painting`].
    Painting(Painting),
    /// Numbers a hand drew as bars, each its share of a range, `0` to `1`: the List node's.
    Numbers(Vec<f32>),
    /// A formula: its text, and the last of it that worked, which is what runs.
    Formula(Formula),
    /// Clips on rows, the timeline's. Shared, so the synth holds the one the editor does until
    /// an edit makes another, and whoever worked something out from it can tell that it is still
    /// the same.
    Timeline(Arc<Timeline>),
    /// A number that moves by keys along a timeline: an automation row's.
    Automation(Automation),
    /// What is pressed along a timeline: an event row's.
    Hits(Hits),
    /// What is played along a timeline: a note row's.
    Notes(Notes),
    /// What of a timeline a node takes into the patches.
    Tag(Of),
    /// The timeline a Timeline node plays, by its node. It may be gone.
    Cue(NodeId),
    /// Which event row of it that node jumps in, by the row's node. It may be gone.
    Lane(NodeId),
}

/// A picture a hand painted, `drawingcanvas`'s: RGBA8, rows top first.
///
/// **In memory it is the pixels, shared.** A snapshot in the undo ring, a pasted copy and the
/// synth's graph all hold the one `Arc` until one of them paints, and the frame the node
/// publishes is that same `Arc`, so the picture reaches the renderer without a copy.
///
/// **In a file it is the name of a PNG** in the project's `assets/`, named by what is in it:
/// `assets/painting-<print>.png`, sixteen hex digits of an FNV-1a over the size and the bytes.
/// Named by content, a file is never overwritten — a painting that changed is a new name —
/// so the project's save writes one before the manifest that names it commits, and a save cut
/// off anywhere opens as the last save whole. A `.ssw` read back holds the name alone,
/// [unread](Self::is_read), until the project that holds the file reads it.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(into = "PaintingFile", from = "PaintingFile")]
pub struct Painting {
    /// `Pixels::Bytes`, always; a frame of no size for a painting that is still a name.
    frame: Arc<Frame>,
    /// Which stroke last finished on it: a number no earlier stroke in this run was given, or
    /// zero for a painting a file brought. Runtime, and not written: what makes the node's
    /// `strokeDone` fire once per stroke, and not on an undo back to an older picture.
    stroke: u64,
    /// The reference, worked out once from the pixels, or the one a file named.
    file: Arc<OnceLock<String>>,
}

/// The form a [`Painting`] takes in a `.ssw`: the reference to its picture file.
#[derive(serde::Serialize, serde::Deserialize)]
struct PaintingFile {
    file: String,
}

impl From<Painting> for PaintingFile {
    fn from(painting: Painting) -> Self {
        Self {
            file: painting.file().to_string(),
        }
    }
}

impl From<PaintingFile> for Painting {
    fn from(saved: PaintingFile) -> Self {
        Self::named(saved.file)
    }
}

/// Where a painting's file lives: the project's `assets/`, which is `project::ASSETS`.
/// `tests/painting.rs` holds the two to one name.
pub const PAINTING_FOLDER: &str = "assets";

impl Painting {
    /// Pixels a hand painted, `width × height × 4` bytes of straight RGBA8, rows top first.
    ///
    /// # Panics
    /// The bytes are not that many — a painting of the wrong length is a caller's bug and would
    /// otherwise reach the renderer as a garbled upload.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>, stroke: u64) -> Self {
        assert_eq!(
            rgba.len(),
            width as usize * height as usize * 4,
            "a {width}x{height} painting"
        );
        Self {
            frame: Arc::new(Frame {
                width,
                height,
                pixels: crate::nodes::Pixels::Bytes(rgba),
            }),
            stroke,
            file: Arc::new(OnceLock::new()),
        }
    }

    /// A painting a file names and nothing has read: what a `.ssw` holds until its project
    /// reads the picture. It draws as a blank canvas and saves as the name it was given.
    pub fn named(file: String) -> Self {
        Self {
            frame: Arc::new(Frame {
                width: 0,
                height: 0,
                pixels: crate::nodes::Pixels::Bytes(Vec::new()),
            }),
            stroke: 0,
            file: Arc::new(OnceLock::from(file)),
        }
    }

    /// Whether the pixels are here, rather than only a file's name.
    pub fn is_read(&self) -> bool {
        self.frame.width > 0 && self.frame.height > 0
    }

    /// The picture as the frame the node publishes, where it has been read.
    pub fn frame(&self) -> Option<&Arc<Frame>> {
        self.is_read().then_some(&self.frame)
    }

    /// Width, height and the bytes, where it has been read.
    pub fn pixels(&self) -> Option<(u32, u32, &[u8])> {
        let frame = self.frame()?;
        Some((frame.width, frame.height, frame.bytes()?))
    }

    /// Which stroke last finished on it. See the field.
    pub fn stroke(&self) -> u64 {
        self.stroke
    }

    /// The same pixels, finished by another stroke. Shares the pixels and the file name.
    #[must_use]
    pub fn with_stroke(&self, stroke: u64) -> Self {
        Self {
            stroke,
            ..self.clone()
        }
    }

    /// The reference its picture file goes by, `assets/painting-<print>.png`. Worked out once
    /// per picture: every clone shares the answer.
    pub fn file(&self) -> &str {
        self.file.get_or_init(|| {
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            let mut eat = |bytes: &[u8]| {
                for b in bytes {
                    hash ^= u64::from(*b);
                    hash = hash.wrapping_mul(0x0100_0000_01b3);
                }
            };
            eat(&self.frame.width.to_le_bytes());
            eat(&self.frame.height.to_le_bytes());
            eat(self.frame.bytes().unwrap_or_default());
            format!("{PAINTING_FOLDER}/painting-{hash:016x}.png")
        })
    }

    /// The bytes it holds, for the undo ring's budget.
    pub fn bytes(&self) -> usize {
        self.frame.bytes().map_or(0, <[u8]>::len)
    }

    /// Whether two paintings are one picture in memory, which is what a snapshot beside the
    /// graph it came from has when nothing painted in between.
    pub fn shares(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.frame, &other.frame)
    }
}

/// Equal pictures, finished by the same stroke. Two read pictures compare their pixels — the
/// same `Arc` first, which is what almost every comparison is — and a picture that is still a
/// name compares by the name.
impl PartialEq for Painting {
    fn eq(&self, other: &Self) -> bool {
        if self.stroke != other.stroke {
            return false;
        }
        match (self.is_read(), other.is_read()) {
            (true, true) => self.shares(other) || self.frame == other.frame,
            _ => self.file() == other.file(),
        }
    }
}

/// A size and a name rather than a megabyte of bytes.
impl std::fmt::Debug for Painting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_read() {
            write!(
                f,
                "Painting({}x{}, stroke {})",
                self.frame.width, self.frame.height, self.stroke
            )
        } else {
            write!(f, "Painting(unread {})", self.file())
        }
    }
}

/// One point of a recorded curve: how far into the recording it was made, and what the value
/// was there.
///
/// Time in seconds from the start of the recording, value normalized to 0..1 — the ends the
/// curve is mapped into are knobs on the node, so moving them re-reads the same recording
/// rather than rewriting it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Point {
    pub time: f32,
    pub value: f32,
}

impl Value {
    /// The range, where this value is one. Saves every reader a `matches!`.
    pub fn range(&self) -> Option<ControlRange> {
        match self {
            Self::Range(r) => Some(*r),
            _ => None,
        }
    }

    /// The text, where this value is some.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(t) => Some(t),
            _ => None,
        }
    }

    /// The recorded curve, where this value is one.
    pub fn points(&self) -> Option<&[Point]> {
        match self {
            Self::Points(p) => Some(p),
            _ => None,
        }
    }

    /// The painted picture, where this value is one.
    pub fn painting(&self) -> Option<&Painting> {
        match self {
            Self::Painting(p) => Some(p),
            _ => None,
        }
    }

    /// The grid's lanes, where this value is one.
    pub fn cells(&self) -> Option<&[String]> {
        match self {
            Self::Cells(c) => Some(c),
            _ => None,
        }
    }

    /// The drawn numbers, where this value is some.
    pub fn numbers(&self) -> Option<&[f32]> {
        match self {
            Self::Numbers(n) => Some(n),
            _ => None,
        }
    }

    /// The formula, where this value is one.
    pub fn formula(&self) -> Option<&Formula> {
        match self {
            Self::Formula(f) => Some(f),
            _ => None,
        }
    }

    /// The timeline, where this value is one.
    pub fn timeline(&self) -> Option<&Arc<Timeline>> {
        match self {
            Self::Timeline(t) => Some(t),
            _ => None,
        }
    }

    /// The number that moves along a timeline, where this value is one.
    pub fn automation(&self) -> Option<&Automation> {
        match self {
            Self::Automation(row) => Some(row),
            _ => None,
        }
    }

    /// What is pressed along a timeline, where this value is that.
    pub fn hits(&self) -> Option<&Hits> {
        match self {
            Self::Hits(row) => Some(row),
            _ => None,
        }
    }

    /// What is played along a timeline, where this value is that.
    pub fn notes(&self) -> Option<&Notes> {
        match self {
            Self::Notes(row) => Some(row),
            _ => None,
        }
    }

    /// What of a timeline a tag is of, where this value is that.
    pub fn tag(&self) -> Option<&Of> {
        match self {
            Self::Tag(of) => Some(of),
            _ => None,
        }
    }

    /// Which timeline a Timeline node plays, where this value is that.
    pub fn cue(&self) -> Option<NodeId> {
        match self {
            Self::Cue(timeline) => Some(*timeline),
            _ => None,
        }
    }

    /// Which event row a Timeline node jumps in, where this value is that.
    pub fn lane(&self) -> Option<NodeId> {
        match self {
            Self::Lane(row) => Some(*row),
            _ => None,
        }
    }

    /// What is written at `step` of `lane` of a grid. Nothing past the end of its lane, nor in a
    /// value that is not a grid.
    fn cell(&self, lane: usize, step: usize) -> Option<u8> {
        let lane = self.cells()?.get(lane)?;
        lane.as_bytes().get(step).copied()
    }

    /// Whether one cell of a grid is lit, tied or not.
    pub fn lit(&self, lane: usize, step: usize) -> bool {
        matches!(self.cell(lane, step), Some(b'x' | b'-'))
    }

    /// Whether one cell of a grid is tied to the one before it.
    pub fn tied(&self, lane: usize, step: usize) -> bool {
        self.cell(lane, step) == Some(b'-')
    }

    /// A grid of `lanes` by `steps`, each cell lit where `lit(lane, step)` says.
    pub fn grid(lanes: usize, steps: usize, lit: impl Fn(usize, usize) -> bool) -> Self {
        Self::written(lanes, steps, |l, s| if lit(l, s) { 'x' } else { '.' })
    }

    /// A grid of `lanes` by `steps`, each cell what `cell(lane, step)` says.
    pub fn written(lanes: usize, steps: usize, cell: impl Fn(usize, usize) -> char) -> Self {
        Self::Cells(
            (0..lanes)
                .map(|l| (0..steps).map(|s| cell(l, s)).collect())
                .collect(),
        )
    }
}

/// One node in the graph.
///
/// The port lists are copied from the node definition at insertion, because a dual port's
/// effective type is this instance's rather than its kind's. Everything else about the kind is
/// read through `def`, which is a pointer and not a copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Which kind of node this is: its definition in the registry, held rather than looked up,
    /// so every reader has the kind without a search. A slug becomes one only where it
    /// arrives as a string, and `def.is_output` is read here so nothing outside `nodes/`
    /// matches on a slug.
    pub def: &'static NodeDef,
    /// Position on the canvas. One position, whichever workspace it is seen on.
    pub pos: Pos2,
    /// The workspaces this node is on. Never empty, and every id names a live workspace.
    ///
    /// A workspace is a view, so visibility is layout in the same sense `pos` is: it is
    /// saved with the project and it is undoable. It is not a control and not an option, so it
    /// stays outside `controls` and the address space.
    pub workspaces: BTreeSet<WorkspaceId>,
    pub inputs: Vec<PortDef>,
    pub outputs: Vec<PortDef>,
    /// A body width a hand set, for the node kinds that let one be dragged — the note, so
    /// far, which is silvia's one resizable node too.
    ///
    /// Document data, like a position: it describes the graph rather than the session, so it
    /// goes through the bus, rides in the file and is undoable. `None` is the width the kind
    /// asks for, which is what every node that was never dragged has.
    ///
    /// Distinct from `NodeDef::width`, which is the same on every node of a kind. This is the
    /// one node's own, and it never goes below the kind's.
    pub dragged_width: Option<f32>,
    /// The height a hand set for the node's text box, for the kinds that hold one — the note
    /// and the Text node. Document data for the same reasons a width is. `None` is the box
    /// its kind declares, in lines; either way the box keeps its height whatever is typed,
    /// and its text scrolls inside it.
    pub dragged_height: Option<f32>,
    /// Current value of each unconnected control, keyed by input port.
    ///
    /// This is the single source of truth for a parameter. The renderer reads it each frame
    /// to set a uniform; the UI writes it. There is no second copy to keep in sync.
    pub controls: HashMap<&'static str, ControlValue>,
    /// What this node keeps for itself. Two things live here, under one map.
    ///
    /// A control's range, where this node's differs from its definition's, stored under the
    /// name of the input port it belongs to. And every value the definition declares, stored
    /// under its own name.
    ///
    /// One map rather than two because they are the same idea — see [`Value`]. A registry
    /// test stops a node declaring a value named after one of its own ports, which is the
    /// only way the two could collide.
    ///
    /// Usually empty. Almost no control in almost any graph moves its range, and almost no
    /// node declares a value at all.
    pub values: BTreeMap<&'static str, Value>,
    /// Current value of each select option, keyed by option key.
    ///
    /// Ordered: the canvas indexes option rows by iteration order, and `HashMap`'s is
    /// unspecified, so rows could swap between runs.
    pub options: BTreeMap<&'static str, String>,
    /// Drawn as a header and nothing else. Document data, like a position: it describes the
    /// graph rather than the session, so it rides in the file and through undo.
    ///
    /// Nothing about the graph changes — the ports still exist, the cables still land, and
    /// the shader is untouched. Only `canvas::rows` yields nothing.
    pub collapsed: bool,
    /// Which of the solid's axes each input reads along, keyed by the input port, where not
    /// what its kind starts it at ([`super::Axes`], `NodeDef::axes`). Document data that the shader reads:
    /// it rides in the file and through undo, and a change rebuilds.
    pub axes: BTreeMap<&'static str, super::Axes>,
}

impl Node {
    /// Whether it makes a sound of notes that it gives as well, so it plays its own where none are
    /// cabled in.
    pub fn plays_itself(&self) -> bool {
        let gives = self.outputs.iter().any(|port| port.ty.is_notes());
        gives && self.def.sound.is_some_and(|role| role.makes().is_some())
    }

    /// Whether `key` is of the notes it plays itself and no input, so no hand is ever on it.
    pub fn is_its_own(&self, key: &str) -> bool {
        self.plays_itself() && super::NOTES.contains(&key) && self.input(key).is_none()
    }

    /// The formula the node holds, where its kind has one. A kind has at most one.
    pub fn formula(&self) -> Option<&Formula> {
        self.values.values().find_map(Value::formula)
    }

    /// The timeline the node holds, where its kind is one.
    pub fn timeline(&self) -> Option<&Arc<Timeline>> {
        self.values.values().find_map(Value::timeline)
    }

    /// The number that moves along a timeline, where the node is a row of one.
    pub fn automation(&self) -> Option<&Automation> {
        self.values.values().find_map(Value::automation)
    }

    /// What is pressed along a timeline, where the node is a row of one.
    pub fn hits(&self) -> Option<&Hits> {
        self.values.values().find_map(Value::hits)
    }

    /// What is played along a timeline, where the node is a row of one.
    pub fn notes(&self) -> Option<&Notes> {
        self.values.values().find_map(Value::notes)
    }

    /// The name of the row of a timeline that the node is: one of a number, one that presses, or one
    /// of notes.
    pub fn row_name(&self) -> Option<&str> {
        // What a node draws on its own face is no row of a timeline: a Piano Roll's notes.
        if !self.def.regions.is_empty() {
            return None;
        }
        self.values.values().find_map(|value| match value {
            Value::Automation(row) => Some(row.name.as_str()),
            Value::Hits(row) => Some(row.name.as_str()),
            Value::Notes(row) => Some(row.name.as_str()),
            _ => None,
        })
    }

    /// What of a timeline the node is, where it is a tag of one.
    pub fn tag(&self) -> Option<&Of> {
        self.values.get(crate::nodes::tag::OF).and_then(Value::tag)
    }

    /// The row of a timeline that the node is what goes into, where it is one of those
    /// ([`crate::nodes::rowinput`]).
    pub fn records(&self) -> Option<RowId> {
        let row = self.values.get(crate::nodes::rowinput::ROW)?.tag()?;
        match row {
            Of::Row(id) => Some(*id),
            _ => None,
        }
    }

    /// What a row of a timeline goes into the patches as: a row of events as each of its ports, and any
    /// other as its first, by which the rest go.
    pub fn ways(&self) -> impl Iterator<Item = &'static crate::nodes::OutputDef> + use<> {
        let many = if self.hits().is_some() { usize::MAX } else { 1 };
        self.def.outputs.iter().take(many)
    }

    /// Which timeline the node plays, where it is a Timeline node with one picked. It may be gone.
    pub fn cue(&self) -> Option<NodeId> {
        self.values.values().find_map(Value::cue)
    }

    /// Which event row it jumps in, where it is a Timeline node with one picked. It may be gone.
    pub fn lane(&self) -> Option<NodeId> {
        self.values.values().find_map(Value::lane)
    }

    /// Whether the node is a field whatever is cabled in: its formula asks where the pixel is.
    pub(super) fn reads_point(&self) -> bool {
        self.formula().is_some_and(|f| f.program().reads_point())
    }

    /// The axes one input reads along ([`super::Axes`]): its own where it has been given
    /// some, otherwise what its kind starts it at, otherwise Front.
    pub fn axes_of(&self, key: &str) -> super::Axes {
        self.axes
            .iter()
            .find(|(k, _)| **k == key)
            .map_or_else(|| self.def.axes_start(key), |(_, a)| *a)
    }

    /// One of the node's own numbers, or its definition's default where nothing is written yet.
    pub fn number(&self, key: &str) -> f32 {
        match self.controls.get(key) {
            Some(ControlValue::Float(v)) => *v,
            _ => self.def.number(key),
        }
    }

    /// One of the node's own options, or its definition's default.
    pub fn option(&self, key: &str) -> &str {
        match self.options.get(key) {
            Some(v) => v,
            None => self.def.option(key).map_or("", |o| o.default),
        }
    }

    /// Its number `key` written to, fitted to the range it has on this node: a knob whose ends
    /// have been narrowed by hand is not pushed outside them.
    pub fn fitted(&self, key: &'static str, v: f32) -> (&'static str, ControlValue) {
        let range = crate::nodes::control_range(self.def, self, key);
        (
            key,
            ControlValue::Float(range.map_or(v, |r| v.clamp(r.min, r.max))),
        )
    }

    pub fn input(&self, key: &str) -> Option<&PortDef> {
        self.inputs.iter().find(|p| p.key == key)
    }

    pub fn output(&self, key: &str) -> Option<&PortDef> {
        self.outputs.iter().find(|p| p.key == key)
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later

//! The running state, the one tick that advances it, and the thread it runs on.
//!
//! [`docs/cpu.md`](../../docs/cpu.md) draws the line this struct is cut along: what a saved
//! file holds — the graph, `Node::controls`, `Node::options` — against what a node
//! *computes*, which is a `Box<dyn CpuNode>` and everything it publishes. The editor keeps
//! the document and the synth keeps the running half, so a field is here exactly when a
//! tick writes it or a tick reads it as input.
//!
//! **The synth keeps its own time.** [`thread`] runs [`Synth::step`] once per display
//! interval from a deadline of its own, on a thread of its own, drawing on the one device the
//! editor paints through. Nothing on the frame thread paces it and nothing on the frame
//! thread blocks it: a minimized editor stops its own presents and the world goes on. `proposals/deterministic-loop.md` is the argument and the measurements.
//!
//! **What crosses, and in which direction.** In, a [`Msg`] on a channel drained at the top
//! of every tick — the graph as a shared `Arc`, the [`Plan`] the compiler built, a press, a
//! seek, the Main Input's choice, the rate, the MIDI map. Out, one [`Snapshot`] per tick,
//! swapped under a mutex held for the length of a `mem::swap`. Neither side waits for the
//! other. What happens once — a deck claim, a value written, a picture read back — rides out
//! in one ordered log per kind, counted, so a snapshot the editor never took delays it and
//! reorders nothing: see [`events`].
//!
//! **The MIDI reader's queue is the synth's**, drained at the top of every tick beside the
//! messages: a knob bound to a control writes that control on this thread's graph and
//! a note bound to an action input is the same press a button sends, so a controller plays
//! the world whether or not the editor is painting. What each tick applied rides out on the
//! snapshot and the editor puts it back through its own bus, which is how the document and
//! the undo history catch up — the shape a deck claim uses, for the same reason.
//!
//! **Every `CpuNode` is born here.** The trait is not `Send` — a cpal stream is not — and it
//! does not need to be: state is created on the first tick after a node appears and dropped
//! on the first tick after it is gone, so a node is created, ticked and dropped on this
//! thread and never crosses. The Main Input's capture and the offline render's writer are
//! the synth's for the same reason.
//!
//! **Another project is not an edit.** Node ids restart at 1 in every project, so anything
//! kept by id — a node's state, a world, a deck, a recording on its way to the document —
//! would land on whichever node of the new project holds that id. A [`Msg::Graph`] carries
//! a count of the projects opened, which Open and New raise and undo never does, and a new
//! one drops all of it here and in the renderer; the clock, the Main Input, MIDI and the fade
//! are the run's and stay. Undo keeps everything, because the graph it restores is the same
//! patch. See `docs/architecture.md#saving-and-opening`.
//!
//! **The renderer is here too, on the one device.** [`Synth::render`] draws the frame
//! the plan describes and publishes, for each Output and the mix, the newest frame the GPU
//! has finished; every window is a viewer that blits one without waiting. The editor still
//! compiles the shaders, because compilation reads the graph it owns; what crosses is the
//! plan in and the snapshot out.

pub mod events;
mod formulas;
mod heads;
pub mod maininput;
pub mod meter;
pub mod offline;
pub mod plan;
pub mod record;
pub mod snapshot;
mod sound;
mod tags;
pub mod takes;
pub mod thread;

pub use events::Events;
pub use meter::{Phases, Work};
pub use plan::{InletPlan, Mix, Mode, OutputPlan, PassPlan, Plan, ProbePlan, Sampling, Why};
pub use record::{RecordEnd, RecordProgress, RecordRequest, Recorded};
pub use snapshot::{
    ClockReport, MainInputReport, PortThumb, RenderReport, SettingWrite, Snapshot, Uniforms,
};
pub use thread::{Beat, Host, Msg};

use crate::clock::Clock;
use crate::compile::{self, UniformProvider, UniformType};
use crate::graph::{ControlValue, Graph, NodeId, PortRef};
use crate::maininput::MainInput;
use crate::midi::Target;
use crate::mixer::{Channel, Claim};
use crate::nodes::cpu::Written;
use crate::nodes::{
    CpuNode, Event, Frame, MainInputFeed, NodeNote, Simulation, TickContext, alpha,
};
use crate::project::AssetPaths;
use crate::render::last::OutputClip;
use crate::render::{
    FrameJob, Gpu, InletJob, Live, OutputJob, OutputMode, PassJob, ProbeJob, Published, Renderer,
    SimJob, SourceJob, UniformValue,
};
use crate::transport::Transport;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Where each of a shader's uniforms gets its value from.
///
/// The providers themselves, not values: a plan carries these and the synth resolves them
/// where it draws, because a control's value and a published uniform number are both read
/// out of state it owns.
pub fn providers(shader: &compile::Shader) -> Vec<(Arc<str>, UniformProvider)> {
    shader
        .uniforms
        .iter()
        .map(|(name, provider)| (Arc::clone(name), provider.clone()))
        .collect()
}

/// Everything the graph computes, and nothing it is.
#[allow(clippy::struct_excessive_bools)]
pub struct Synth {
    /// The graph the tick runs over: the editor's, as it stood after the last edit.
    ///
    /// **Shared, and written only as a copy.** The editor and its undo ring hold the same
    /// `Arc`, and `Graph` is `Sync`, so reading it from here is reading theirs. A knob or a
    /// tick writing a control goes through `Arc::make_mut`: the first write after a
    /// graph arrives copies it — pointer bumps, and the one node written — and the rest
    /// write that copy in place, because nothing else holds it.
    graph: Arc<Graph>,
    /// The clips on its timelines that are Outputs that read a tag.
    clips: Arc<HashSet<OutputClip>>,
    /// The numbers typed in its formulas, and in the formulas of shaders still drawing.
    formulas: formulas::Formulas,
    /// How many graphs have been handed over: the same number over a frame is a frame that
    /// crossed nothing.
    generation: u64,
    /// Which project the graph is, as [`Msg::Graph`] counts them. See
    /// [`Synth::replace_project`].
    project: u64,
    /// How many snapshots have gone out. `Snapshot::seq`, so the mailbox can tell newer
    /// from older.
    seq: u64,
    /// The one clock.
    clock: Clock,
    /// The playhead over it, which every speed integrates. See [`crate::transport`].
    transport: Transport,
    /// Where each node was on the transport when it last ticked, so its next tick's advance
    /// is its own: the whole gap for a node that slept on a closed tab.
    seen: HashMap<NodeId, crate::transport::Seen>,
    /// Every free-running node's own playheads: its Speed integrated against its advance, the
    /// one place a node's time is kept (`nodes::timing::Pace`). Dropped when it loops.
    paces: HashMap<NodeId, crate::nodes::timing::Pace>,
    /// Where every timeline is, and which has the transport.
    heads: heads::Heads,
    /// The same, for the Main Input's clip, which ticks every tick.
    main_input_seen: Option<crate::transport::Seen>,
    /// One tick per this many milliseconds, from the editor's display or the preference.
    interval_ms: f32,
    /// Each CPU node's state, with the slug it was created for. Ids restart at 1 in every
    /// graph, so a state is only reused while the node under that id is the same kind.
    cpu: HashMap<NodeId, (&'static str, Box<dyn CpuNode>)>,
    /// What every uniform number output published this frame, in `f64` and never wrapped —
    /// a gear's Cycles, the Time node's Seconds, a Math node's sum of them — and under each
    /// Time key, where that node is: an unplugged Time's ambient reading, a free-running
    /// node's own playhead. Every CPU reader takes the `f64`; a shader's Time takes it split
    /// into a whole part and a fraction, and any other shader input its `f32` ([`Self::resolve`]).
    uniforms: HashMap<PortRef, f64>,
    /// What every uniform color output published this frame, beside `uniforms` rather than
    /// inside it: the two kinds are read by different callers — one becomes a `float`
    /// uniform and a number on a row, the other a `vec4` and a swatch — and a map per kind
    /// keeps both lookups a plain `get` with nothing to unwrap.
    uniform_colors: HashMap<PortRef, [f32; 4]>,
    /// What every number list output published this frame, a third map beside the two for
    /// the third rate.
    lists: HashMap<PortRef, Vec<f64>>,
    /// What every color list output published this frame, straight.
    color_lists: HashMap<PortRef, Vec<[f32; 4]>>,
    /// What every text output says, by port.
    texts: HashMap<PortRef, Arc<str>>,
    /// What every texture-publishing CPU node published this frame.
    frames: HashMap<PortRef, Arc<Frame>>,
    /// Every simulation a node steps on the GPU: its shape as the last tick left it, and the
    /// passes no frame job has taken yet. See [`crate::nodes::sim`].
    sims: HashMap<PortRef, Simulation>,
    /// Every action edge fired this frame, by the output port that fired it. Cleared at the
    /// top of each tick: an event lives for one frame.
    actions: HashMap<PortRef, Vec<Event>>,
    /// What `actions` held at the end of the tick before: what a cable the tick's order runs
    /// backwards delivers this tick ([`Graph::reads_late`]).
    late_actions: HashMap<PortRef, Vec<Event>>,
    /// The number outputs put somewhere this frame rather than moved there: a gear's Reset.
    /// Cleared at the top of each tick, as an event is. [`TickContext::jump`].
    jumps: HashSet<PortRef>,
    /// Where a hand dragged a picture's scrubber, waiting for the next tick to act on it.
    /// One-shot, unlike `held`: a seek is a place asked for once, so it is cleared as soon as
    /// the ticks have read it. Not a command and not an edit — where a clip is playing from
    /// is the node's own state, not the document's.
    seeks: HashMap<NodeId, f32>,
    /// What a hand did on a node's own surface, waiting for the next tick: one-shot, as a
    /// seek is, and for the same reason not an edit — a pad's wells are its runtime state.
    touches: HashMap<NodeId, Vec<crate::nodes::cpu::Touch>>,
    /// Action ports whose button is held. Not a command and not an edit: a press is a hand
    /// on an instrument, like a pan or a View toggle, and it never reaches the undo
    /// history.
    held: HashSet<PortRef>,
    /// What `held` was on the previous tick, so a button on an Output — which has no
    /// `tick` of its own to remember it — is read as a press on the frame it goes down.
    prev_held: HashSet<PortRef>,
    /// The pointer's half of `held`: the buttons the canvas drew a finger on this frame.
    /// Replaced wholesale every frame, which is why it is not `held` itself.
    held_pointer: HashSet<PortRef>,
    /// Every other source's half: a note from a controller, a test, an agent. Held until
    /// let go, and never touched by the canvas.
    held_apart: HashSet<PortRef>,
    /// What is recorded into the rows of a timeline, and which of them are armed.
    takes: takes::Takes,
    /// Each measuring node's slot after the last frame the GPU finished, out of the one
    /// Output picked for it. Written where the frame was drawn, read by the next tick.
    readbacks: HashMap<NodeId, [u32; compile::TAP_WORDS]>,
    /// Each varying output's thumbnail, from the last pass that drew it.
    thumbs: HashMap<PortRef, Arc<PortThumb>>,
    /// What the Main Input panel has open: the camera, the capture, the screen cast. The
    /// *choice* is in the project; this is what it costs. See [`maininput::Live`].
    main_input: maininput::Live,
    /// The choice itself, as the panel last left it.
    main_input_choice: MainInput,
    /// Thresholds the Main Input crossed since the last frame, collected once and fired by
    /// every `maininput` node, because they are all reading the one signal.
    main_input_crossings: Vec<crate::audio::Crossing>,
    /// Where an asset reference points, as a value the editor sends rather than a borrow of
    /// the project.
    assets: AssetPaths,
    /// What the editor last described: the shaders, the uniform providers, the mix, and
    /// which nodes are awake. Kept and redrawn every tick, because the synth ticks when the
    /// editor is not painting.
    plan: Plan,
    /// Which Output is on each deck, **as the mix being rendered has it**.
    ///
    /// A `Show on A` is an action input read inside the tick, so a sequencer lane or a
    /// Master Gear's Trigger can cut decks with nobody watching the editor — and the editor is
    /// what owns the project's mixer. If the claim only took effect where the editor applied
    /// it, a minimized editor would hold every cut until it came back and then land them all
    /// at once. So the claim lands here, on the mix this thread renders, and the editor
    /// reconciles the project's mixer from `Events::decks` and republishes a plan that
    /// agrees — one tick out and one frame back.
    ///
    /// Only *which Output is on which deck* is here. The mix resolution stays the plan's and
    /// the fade and the crossfade method the editor's last [`Msg::Fade`]: no action input
    /// touches them, so nothing inside a tick can move them and there is nothing for the two
    /// sides to disagree about.
    decks: (Option<NodeId>, Option<NodeId>),
    /// The decks as the **last plan** stated them, so a plan built before the editor saw a
    /// claim does not undo it: the plan's decks are adopted only where they changed.
    planned_decks: (Option<NodeId>, Option<NodeId>),
    /// The MIDI reader's queues, drained at the top of every tick. More than one because
    /// there are two ways in — the device's reader thread, and the editor's own seam, which
    /// is what a test posts a message through on a box with nothing plugged in.
    midi: Vec<std::sync::mpsc::Receiver<crate::midi::Wire>>,
    /// The map, as the editor last published it. A copy, so reading it costs the tick
    /// nothing and the editor is free to edit its own.
    midi_map: crate::midi::Bindings,
    /// A control is waiting to be learned, so nothing is driven. The editor owns learning —
    /// it needs the pointer — and says when it starts and stops.
    midi_learning: bool,
    /// Every control a bound knob or a tick has written, and every option a tick has, that the
    /// editor has not answered for: the newest value of each, republished whole every tick and retired where the editor's
    /// own graph shows it has landed. See [`MidiWrite`].
    ///
    /// **One entry per control, not a list of writes.** A window of writes would be a window:
    /// a long sweep of one knob would push another knob's last value out of it and that
    /// control would never reach the document, while `published` here went on restoring it on
    /// every graph — the world and the file disagreeing for the rest of the session. A map
    /// keyed by the control cannot lose one, however long the editor is away.
    midi_owned: HashMap<PortRef, MidiWrite>,
    /// The fade, where a bound knob has moved it and the editor has not answered for it.
    /// The same shape as an entry in `midi_owned`, for the same reason: what the arriving
    /// plan says is measured against what the last one said, and unchanged there means the
    /// editor has not seen the write yet, so the knob's value stands.
    midi_balance: Option<RigWrite<f32>>,
    /// The Master, by the same rule.
    midi_master: Option<RigWrite<f32>>,
    /// Blackout and Freeze, where a bound note or CC has switched them and the editor has not
    /// answered for it: the fade's rule, for the mixer's two presses.
    midi_blackout: Option<RigWrite<bool>>,
    midi_freeze: Option<RigWrite<bool>>,
    /// The fade and the crossfade method the mix is drawn with: the editor's last
    /// [`Msg::Fade`], or where a bound fader has since put the fade.
    balance: f32,
    method: crate::mixer::Method,
    /// How bright the mix goes out, by the same two. See [`crate::mixer::Mixer::master`].
    master: f32,
    /// Blackout and Freeze as the mix is drawn: the editor's last [`Msg::Fade`], or where a
    /// bound note has since switched them. See [`crate::mixer::Mixer::blackout`].
    blackout: bool,
    freeze: bool,
    /// **Soft takeover**, the preference: a CC whose value disagrees with its control's moves
    /// nothing until the fader passes the control's value. See [`picks_up`].
    soft_takeover: bool,
    /// Where each bound fader last was, as the 0–127 it sent, so the next message can tell
    /// whether it passed its control's value on the way.
    faders: HashMap<Target, u8>,
    /// Every bound control whose fader is out of pick-up, and where that fader is in the
    /// control's own units: the ghost mark the control wears. Empty with soft takeover off.
    ghosts: HashMap<Target, f32>,
    /// The last [`Msg::Fade`]'s `seq`, handed back on every snapshot.
    fade_seq: u64,
    /// Which triggers, on which devices, are holding each action input down, so two notes
    /// bound to one target are two hands on it: the button comes up when the last of them
    /// does. The device, so one that goes away lets go of what it held and nothing else.
    midi_notes: HashMap<PortRef, HashSet<(crate::midi::Device, crate::midi::Trigger)>>,
    /// The keyboards, for the nodes that play their notes.
    keys: crate::midi::Keys,
    /// Every one-shot event the editor has not acknowledged, one ordered log per kind — the
    /// MIDI messages read among them, for the monitor and for learning, since the writes
    /// above are how a value travels. See [`events`].
    events: Events,
    /// The count learning began at, or `u64::MAX` while nothing is learning. The editor binds
    /// only from a message read **after** it asked, so a message this thread had already
    /// driven a control with does not also become the binding.
    midi_learn_from: u64,
    /// The per-node half of the snapshot, filled by each tick while something is drawing it.
    notes: HashMap<NodeId, NodeNote>,
    /// Each CPU node's own error, where it has one.
    faults: HashMap<NodeId, String>,
    scopes: HashMap<NodeId, Scope>,
    /// What each node says under its trace, as `(key, value)` cells — `adsr`'s gate and stage.
    captions: HashMap<NodeId, Vec<(&'static str, String)>>,
    playheads: HashMap<NodeId, f32>,
    /// What makes the show's sound. See [`sound`].
    sound: sound::Sound,
    /// The offline render, while one is running. It drives the clock and steps frames, and
    /// it runs here because it owns the context and the nodes. See [`offline`].
    offline: Option<offline::Render>,
    /// How the last render ended, until the next one starts.
    outcome: Option<(u64, crate::app::render::Outcome)>,
    /// Every live recording, running or stopped and waiting for its last reads. See
    /// [`record`].
    recordings: Vec<record::Recording>,
    /// Recordings whose writer is closing the file, polled each tick until it has.
    finishing: Vec<record::Finishing>,
    /// The renderer, on the synth's own [`Gpu`], which it holds. `None` where there is no GPU
    /// at all — every test, and egui_kittest.
    ///
    /// **Made current once, on this thread, and left current.** The context is the synth's
    /// for the life of the run; nothing enters it and nothing leaves it.
    renderer: Option<Renderer>,
    /// What the last frame published, for the viewers. An `Arc` because every paint
    /// callback in the frame holds one and none of them may copy it.
    published: Arc<Published>,
    /// The same, in the slot a window painted outside the editor's pass reads — a picture
    /// window. Written **here**, on every tick, because the frame thread does not run while
    /// the editor is minimized and that is exactly when a picture window must go on showing
    /// new frames.
    live: Arc<Live>,
    /// Where the pointer is over each surface. Written by whoever sees it — the pictures
    /// thread's own `wl_pointer`, or the editor's egui — and read once at the top of every
    /// tick, the way every device here is read.
    pointer: Arc<crate::pointer::Feed>,
    /// The buffer this tick writes its snapshot into, swapped with the editor's at the end
    /// of the tick. Held rather than allocated so the maps keep their capacity.
    out: Box<Snapshot>,
    /// Where each tick's milliseconds went, while the Status box is open. See [`meter`].
    laps: meter::Laps,
    /// The nodes an open workspace, or a claimed deck, leaves awake. Everything else is
    /// suspended and does not tick.
    awake: HashSet<NodeId>,
    /// Whether anything will read the per-node half of the snapshot. False with no canvas
    /// on screen and no picture in a window of its own.
    report: bool,
    /// Whether the Status box is open, which is the only thing that reads the CPU lines.
    status: bool,
    /// Whether the Main Input panel is unfolded, the only reason its picture is uploaded.
    main_input_preview: bool,
    /// How many Outputs the last job drew, for the Status box.
    drawn: usize,
}

use crate::audio::Scope;

/// A control a bound knob has written, and what the editor's last graph said it was.
///
/// `published` is the whole of the clobber guard: an arriving graph still carrying it was
/// built before the editor saw the write, and the knob's `value` stands. A graph carrying
/// anything else has answered for the write, and the entry goes — which also cancels it, so
/// a hand that moved the same control is not overwritten a frame later.
///
/// A **range narrowed between the write and the reconcile** converges inside that frame: the
/// editor fits the command to the new range, publishes a value that is therefore not
/// `published`, the entry is retired, and the next tick adopts the editor's — the document
/// and the tick agree on the fitted value rather than on the one the old range scaled.
/// [`MidiWrite`] for the mixer's controls — the fade, the Master, Blackout, Freeze — whose values are
/// plain values on the mix rather than controls on the graph.
#[derive(Clone, Copy)]
struct RigWrite<T> {
    published: T,
    value: T,
}

impl<T: Copy + PartialEq> RigWrite<T> {
    /// What the editor sent, against a write a knob or a note made: the knob's value stands
    /// while the editor's is still the one the knob moved away from, and the editor's is
    /// adopted, and the write retired, once it says anything else — or once a hand moved the
    /// control, which is later and wins even where it put it back where the knob found it.
    /// See [`Msg::Fade`].
    fn adopt(held: &mut Option<Self>, sent: T, hand: bool, current: &mut T) {
        if let Some(write) = held.filter(|w| !hand && w.published == sent) {
            *current = write.value;
        } else {
            *held = None;
            *current = sent;
        }
    }

    /// A knob or a note moved this control to `value`, from `current`.
    fn write(held: &mut Option<Self>, current: &mut T, value: T) {
        let published = *current;
        *current = value;
        held.get_or_insert(Self { published, value }).value = value;
    }
}

/// **Soft takeover**: whether a fader that sent `code`, and last sent `last`, may move a
/// control standing at `current`. `at` turns a 0–127 code into the control's own units, as
/// the binding scales it.
///
/// It may when the control is within one code of where the fader is now, or still within one
/// code of where the fader last was — it is following — or when the move from the last code
/// to this one passed over it. A first message, with no last code, takes over only near.
pub fn picks_up(at: impl Fn(u8) -> f32, last: Option<u8>, code: u8, current: f32) -> bool {
    let around = |c: u8| {
        let (lo, hi) = (at(c.saturating_sub(1)), at(c.saturating_add(1).min(127)));
        current >= lo.min(hi) - f32::EPSILON && current <= lo.max(hi) + f32::EPSILON
    };
    around(code)
        || last.is_some_and(|last| {
            let (from, to) = (at(last), at(code));
            around(last) || (current >= from.min(to) && current <= from.max(to))
        })
}

struct MidiWrite {
    published: Setting,
    value: Written,
    fired: bool,
}

/// What a node holds under one of its own keys: a control's value or an option's choice.
#[derive(Debug, Clone, PartialEq)]
enum Setting {
    Control(ControlValue),
    Option(String),
}

impl Setting {
    /// What `port`'s node holds under its key, read as the kind of thing `like` writes.
    fn of(graph: &Graph, port: PortRef, like: Written) -> Option<Self> {
        let node = graph.get(port.node)?;
        match like {
            Written::Number(_) => node.controls.get(port.key).copied().map(Self::Control),
            Written::Choice(_) => node.options.get(port.key).cloned().map(Self::Option),
        }
    }

    /// Whether this already says what `value` writes.
    fn says(&self, value: Written) -> bool {
        match (self, value) {
            (Self::Control(had), Written::Number(v)) => *had == ControlValue::Float(v),
            (Self::Option(had), Written::Choice(v)) => had == v,
            _ => false,
        }
    }
}

/// Put `value` on `port`'s node.
fn put(graph: &mut Graph, port: PortRef, value: Written) {
    let Some(node) = graph.get_mut(port.node) else {
        return;
    };
    match value {
        Written::Number(v) => {
            node.controls.insert(port.key, ControlValue::Float(v));
        }
        Written::Choice(v) => {
            node.options.insert(port.key, v.to_string());
        }
    }
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            graph: Arc::default(),
            clips: Arc::default(),
            formulas: formulas::Formulas::default(),
            generation: 0,
            project: 0,
            seq: 0,
            clock: Clock::new(),
            transport: Transport::default(),
            seen: HashMap::new(),
            heads: heads::Heads::default(),
            paces: HashMap::new(),
            main_input_seen: None,
            interval_ms: thread::DEFAULT_INTERVAL_MS,
            cpu: HashMap::new(),
            uniforms: HashMap::new(),
            uniform_colors: HashMap::new(),
            lists: HashMap::new(),
            color_lists: HashMap::new(),
            texts: HashMap::new(),
            frames: HashMap::new(),
            sims: HashMap::new(),
            actions: HashMap::new(),
            late_actions: HashMap::new(),
            jumps: HashSet::new(),
            takes: takes::Takes::default(),
            seeks: HashMap::new(),
            touches: HashMap::new(),
            held: HashSet::new(),
            prev_held: HashSet::new(),
            held_pointer: HashSet::new(),
            held_apart: HashSet::new(),
            readbacks: HashMap::new(),
            thumbs: HashMap::new(),
            main_input: maininput::Live::default(),
            main_input_choice: MainInput::default(),
            main_input_crossings: Vec::new(),
            assets: AssetPaths::default(),
            plan: Plan::default(),
            decks: (None, None),
            planned_decks: (None, None),
            midi: Vec::new(),
            midi_map: crate::midi::Bindings::default(),
            midi_learning: false,
            midi_owned: HashMap::new(),
            midi_balance: None,
            midi_master: None,
            midi_blackout: None,
            midi_freeze: None,
            balance: crate::render::MixerJob::default().balance,
            master: crate::render::MixerJob::default().master,
            method: crate::mixer::Method::default(),
            blackout: false,
            freeze: false,
            soft_takeover: false,
            faders: HashMap::new(),
            ghosts: HashMap::new(),
            fade_seq: 0,
            midi_notes: HashMap::new(),
            keys: crate::midi::Keys::default(),
            events: Events::default(),
            midi_learn_from: u64::MAX,
            notes: HashMap::new(),
            faults: HashMap::new(),
            scopes: HashMap::new(),
            captions: HashMap::new(),
            playheads: HashMap::new(),
            sound: sound::Sound::default(),
            offline: None,
            outcome: None,
            recordings: Vec::new(),
            finishing: Vec::new(),
            renderer: None,
            published: Arc::default(),
            live: Arc::default(),
            pointer: Arc::default(),
            out: Box::default(),
            laps: meter::Laps::default(),
            awake: HashSet::new(),
            report: false,
            status: false,
            main_input_preview: false,
            drawn: 0,
        }
    }
}

impl Synth {
    // ------------------------------------------------------------ what crosses in

    /// Apply one message. The whole of the editor's side of the seam.
    pub fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Graph { mut graph, project } => {
                if project != self.project {
                    self.replace_project(project);
                }
                // A control a knob wrote survives a graph built before the editor saw the
                // write. The same rule the decks keep, and the same comparison: what the
                // arriving graph says is measured against what the **last** one said, not
                // against what this thread is holding — unchanged there means the editor has
                // not answered for the write yet, so the knob's value stands. Where it has
                // changed the editor has seen it, by reconciling the write or by a hand
                // moving the same control, and the editor's value is the document's.
                //
                // Written only where the arriving graph disagrees with the knob, so a graph it
                // has nothing to say about stays the editor's own and is not copied.
                self.midi_owned.retain(|port, held| {
                    let Some(published) = Setting::of(&graph, *port, held.value) else {
                        return false;
                    };
                    if published != held.published {
                        return false;
                    }
                    if !published.says(held.value) {
                        put(Arc::make_mut(&mut graph), *port, held.value);
                    }
                    true
                });
                self.graph = graph;
                self.clips = Arc::new(tags::own_clips(&self.graph));
                self.formulas.take(&self.graph);
                self.sound.look_again();
                self.generation += 1;
            }
            Msg::Plan(plan) => {
                // A shader is one-shot and a plan outlives the frame that built it: a
                // source kept here would be uploaded again on every tick until the next
                // edit. Whatever the renderer did not take is asked for again by the
                // editor, which reads `awaiting_shader` off the snapshot.
                let planned = (plan.mixer.a, plan.mixer.b);
                // Adopted only where the editor actually changed them. A plan built before
                // the editor had seen this tick's claim still names the old deck, and taking
                // it wholesale would undo a cut a sequencer made a tick ago.
                if planned.0 != self.planned_decks.0 {
                    self.decks.0 = planned.0;
                }
                if planned.1 != self.planned_decks.1 {
                    self.decks.1 = planned.1;
                }
                self.planned_decks = planned;
                let mut plan = *plan;
                // A shader is one-shot, and a plan is replaced whole. The editor builds one
                // on every frame that changes what a plan reads and this thread drains all
                // of them at the top of a tick, so the plan carrying a fresh source can be
                // superseded before the renderer sees it — and a source the job has not taken yet is still in
                // `self.plan`, because `job` takes it out. Carry it over rather than lose
                // it: that was a new Output staying black until the next recompile.
                for out in &mut plan.outputs {
                    if out.shader.is_none() {
                        out.shader = self
                            .plan
                            .outputs
                            .iter_mut()
                            .find(|o| o.node == out.node)
                            .and_then(|o| o.shader.take());
                    }
                }
                for pass in &mut plan.passes {
                    if pass.shader.is_none() {
                        pass.shader = self
                            .plan
                            .passes
                            .iter_mut()
                            .find(|p| p.key == pass.key)
                            .and_then(|p| p.shader.take());
                    }
                }
                for probe in &mut plan.probes {
                    if probe.shader.is_none() {
                        probe.shader = self
                            .plan
                            .probes
                            .iter_mut()
                            .find(|p| p.output == probe.output)
                            .and_then(|p| p.shader.take());
                    }
                }
                // A port no pass draws any more has no thumbnail to hold, and a node no pass
                // measures has no reading: a tap cut loose loses its number instead of
                // freezing it. A pass that stopped drawing is still in the plan, so what it
                // measured holds its last.
                let thumbed: HashSet<PortRef> = plan
                    .passes
                    .iter()
                    .flat_map(|p| p.thumbs.iter().map(|(port, _)| *port))
                    .collect();
                self.thumbs.retain(|port, _| thumbed.contains(port));
                let measured: HashSet<NodeId> = plan
                    .passes
                    .iter()
                    .flat_map(|p| p.tap_nodes.iter().copied())
                    .collect();
                self.readbacks.retain(|id, _| measured.contains(id));
                self.plan = plan;
            }
            Msg::Inputs {
                live,
                report,
                status,
                assets,
                main_input,
                main_input_preview,
                timeline,
                tab,
                armed,
            } => {
                self.takes.armed = armed;
                self.heads.tab = tab;
                self.heads.ask(timeline, &self.graph, &mut self.transport);
                if self.awake != live || self.assets != assets {
                    self.sound.look_again();
                }
                self.awake = live;
                self.report = report;
                self.status = status;
                self.assets = assets;
                self.main_input_choice = main_input;
                self.main_input_preview = main_input_preview;
            }
            Msg::Fade {
                balance,
                method,
                master,
                blackout,
                freeze,
                hands,
                seq,
            } => {
                // A fade a knob moved survives a fade sent before the editor saw the move, by
                // the rule the controls above keep: measured against what the **last** one
                // said. Changed there means the editor has answered — by reconciling the
                // write, or by a hand on the fade, which is later and wins. The Master,
                // Blackout and Freeze keep the same rule, each on its own.
                RigWrite::adopt(
                    &mut self.midi_balance,
                    balance,
                    hands.balance,
                    &mut self.balance,
                );
                RigWrite::adopt(
                    &mut self.midi_master,
                    master,
                    hands.master,
                    &mut self.master,
                );
                RigWrite::adopt(
                    &mut self.midi_blackout,
                    blackout,
                    hands.blackout,
                    &mut self.blackout,
                );
                RigWrite::adopt(
                    &mut self.midi_freeze,
                    freeze,
                    hands.freeze,
                    &mut self.freeze,
                );
                self.method = method;
                self.fade_seq = seq;
            }
            Msg::MidiIn(rx) => self.midi.push(rx),
            Msg::MidiMap(map) => {
                self.midi_map = *map;
                // A control no longer bound has no fader to steer back to it.
                let bound: HashSet<Target> = self.midi_map.iter().map(|(_, b)| b.target).collect();
                self.ghosts.retain(|target, _| bound.contains(target));
                self.faders.retain(|target, _| bound.contains(target));
            }
            Msg::SoftTakeover(on) => {
                self.soft_takeover = on;
                if !on {
                    self.ghosts.clear();
                }
            }
            Msg::MidiReleaseAll => {
                self.release_notes(|_| true);
                self.keys.release_all();
            }
            Msg::MidiLearn(on) => {
                self.midi_learning = on;
                self.midi_learn_from = if on {
                    self.events.midi.count()
                } else {
                    u64::MAX
                };
            }
            Msg::Press(port, down) => {
                if down {
                    self.held_apart.insert(port);
                } else {
                    self.held_apart.remove(&port);
                }
                self.gather_held();
            }
            Msg::PointerHeld(held) => {
                self.held_pointer = held;
                self.gather_held();
            }
            Msg::Seeks(seeks) => self.seeks.extend(seeks),
            Msg::Touches(touches) => {
                for (node, touch) in touches {
                    self.touches.entry(node).or_default().push(touch);
                }
            }
            Msg::ResetCpu => self.reset_cpu(),
            // A timeline that has the transport stops and starts at its own ends.
            Msg::Unpause => self.heads.unpause(&mut self.transport),
            Msg::Transport(command) => match self.heads.leads() {
                Some(id) => self.head_command(id, command),
                None => self.transport.apply(command),
            },
            Msg::Head(id, command) => self.head_command(id, command),
            Msg::Interval(ms) => self.interval_ms = ms.max(1.0),
            Msg::ReopenVideo => self.main_input.reopen_video(),
            Msg::ForgetDevices => self.main_input.forget_devices(),
            Msg::Thumbnails(nodes) => {
                if let Some(r) = &mut self.renderer {
                    for node in nodes {
                        r.request_thumbnail(node);
                    }
                }
            }
            Msg::StartRender(request) => {
                self.start_render(request.output, &request.settings, request.seq);
            }
            Msg::CancelRender => {
                if let Some(r) = &mut self.offline {
                    r.cancel();
                }
            }
            Msg::StartRecord(request) => self.start_recording(*request),
            Msg::StopRecord(output) => self.stop_recording(output),
            Msg::Roll(request) => self.start_roll(request),
            Msg::EndRoll => self.end_roll(),
        }
    }

    fn head_command(&mut self, id: NodeId, command: crate::transport::Command) {
        let timeline = self.graph.get(id).and_then(|n| n.timeline());
        self.heads
            .command(id, command, timeline.map(|t| &**t), &mut self.transport);
    }

    /// The interval a tick is paced to, in milliseconds.
    pub fn interval_ms(&self) -> f32 {
        self.interval_ms
    }

    /// What this thread's own copy of the graph says a control is: the value the tick just
    /// drew from, which is not the document's while a knob has moved and the editor has not
    /// run. `None` for a port that is not a control here.
    pub fn control(&self, port: PortRef) -> Option<ControlValue> {
        self.graph.get(port.node)?.controls.get(port.key).copied()
    }

    /// Which Output is on each deck **as the mix being rendered has it**, which is ahead of
    /// the project's mixer by however long the editor has not run. [`Synth::claim_decks`] is
    /// what puts a claim here.
    pub fn decks(&self) -> (Option<NodeId>, Option<NodeId>) {
        self.decks
    }

    // ------------------------------------------------------------ the one step

    /// One tick of the world: advance the clock, run every CPU node, draw the frame, and
    /// leave a snapshot.
    ///
    /// The one body both paths run. [`thread::run`] calls it from the synth thread's own
    /// loop and `App::tick` calls it inline where there is no GPU, so a test and a
    /// performance execute the same code through the same channel and the same swap.
    pub fn step(&mut self, beat: Beat) {
        // Before anything reads the graph or the buttons: a message applied after the tick
        // that read them would reach the audience a frame late, which is the whole thing
        // this is here to fix.
        self.take_midi();
        self.laps.lap(Work::Midi);
        // A render drives the clock itself, and the wall is not consulted while it does.
        if self.offline.is_some() {
            self.render_frame();
            return;
        }
        self.heads.settle(&self.graph, &mut self.transport);
        // The clock moves, and the transport reads it. A live step bounds a stateful node's
        // `dt` at `MAX_DT`; a stepped frame is not a stall, and is not bounded.
        let limit = match beat {
            Beat::Wall(now) => {
                self.clock.tick(now);
                self.transport.follow(self.clock.elapsed());
                crate::transport::MAX_DT
            }
            Beat::Delta(dt) => {
                self.clock.advance(dt);
                self.transport.follow(self.clock.elapsed());
                crate::transport::MAX_DT
            }
            Beat::At(t) => {
                self.clock.set_elapsed(t);
                self.transport.drive(t, t);
                f32::INFINITY
            }
        };
        self.heads.tick(&self.graph, &mut self.transport);
        self.follow_roll();
        self.hear_rows();
        let decks = self.tick(limit);
        self.write_notes();
        self.say_sound(!matches!(beat, Beat::Wall(_)));
        self.claim_decks(&decks);
        for claim in decks {
            self.events.decks.push(claim);
        }
        self.laps.lap(Work::Nodes);
        self.record_ask();
        self.render();
        self.record_collect();
        self.publish();
    }

    /// The top of a tick, before the editor's messages are drained: the last one's laps are
    /// folded, and this one's begin while the Status box is open.
    pub(crate) fn begin_tick(&mut self) {
        self.laps.begin(self.status);
    }

    /// The CPU time since the last lap of this tick was `work`'s.
    pub(crate) fn lap(&mut self, work: Work) {
        self.laps.lap(work);
    }

    /// The thread slept `took` to its deadline since the last lap.
    pub(crate) fn slept(&mut self, took: std::time::Duration) {
        self.laps.slept(took);
    }

    /// The one place per-frame CPU work happens.
    ///
    /// Every node with a CPU half ticks once, in topological order, so a producer's uniform
    /// number is published before its consumer reads it. State is created on the first tick
    /// after the node appears and dropped on the first tick after it is gone — a microphone
    /// or a camera lives exactly as long as its node.
    ///
    /// What it returns is the decks an Output was put on or taken off this tick, by a hand on
    /// `Show on A` or by an event arriving down that port: an Output has no `tick` of its own to notice
    /// either, and the reading of a button is an edge against the previous tick's, which is
    /// the tick's to close.
    fn tick(&mut self, limit: f32) -> Vec<Claim> {
        self.tick_only(limit, None)
    }

    /// The nodes whose picture is not yet the one they asked for: see
    /// [`crate::nodes::CpuNode::waiting`]. A suspended node is not one of them: it does not
    /// tick, so what it waits for never arrives.
    pub(super) fn waiting(&self) -> Vec<NodeId> {
        self.cpu
            .iter()
            .filter(|(id, (_, state))| self.awake.contains(id) && state.waiting())
            .map(|(id, _)| *id)
            .collect()
    }

    /// Whether anything waits for longer than a decoder takes to a frame: see
    /// [`crate::nodes::CpuNode::preparing`].
    pub(super) fn preparing(&self) -> bool {
        let mut nodes = self.cpu.iter();
        let node = nodes.any(|(id, (_, state))| self.awake.contains(id) && state.preparing());
        node || self.main_input.preparing()
    }

    /// A tick of `only` these nodes where it names some, every node where it is `None`: what
    /// a render holding a frame for a clip ticks again, with the transport where it was, so
    /// nothing else takes a second step.
    fn tick_only(&mut self, limit: f32, only: Option<&HashSet<NodeId>>) -> Vec<Claim> {
        let elapsed = self.clock.elapsed();
        // What a node ticking for the first time, or with no CPU half, sees of the transport:
        // this tick's own motion.
        let now = self.transport.time_since(None);
        // A handle rather than a borrow: the loop below wants `&mut self` for everything it
        // publishes, and an `Arc` bump is the price of holding the graph still across it.
        // Dropped before the writes at the end, so they find the graph unshared here.
        let held = Arc::clone(&self.graph);
        let graph = held.as_ref();

        // Drop state for nodes that left, or whose id now belongs to a different kind. A
        // stale uniform number would otherwise keep feeding a uniform for a node that
        // is not there.
        self.cpu
            .retain(|id, (slug, _)| graph.get(*id).is_some_and(|n| n.def.slug == *slug));
        self.uniforms.retain(|p, _| graph.get(p.node).is_some());
        self.uniform_colors
            .retain(|p, _| graph.get(p.node).is_some());
        self.lists.retain(|p, _| graph.get(p.node).is_some());
        self.color_lists.retain(|p, _| graph.get(p.node).is_some());
        self.texts.retain(|p, _| graph.get(p.node).is_some());
        self.frames.retain(|p, _| graph.get(p.node).is_some());
        self.sims.retain(|p, _| graph.get(p.node).is_some());
        self.seen.retain(|id, _| graph.get(*id).is_some());
        self.paces
            .retain(|id, _| graph.get(*id).is_some_and(crate::nodes::timing::runs_free));
        // Edges do not survive a frame. A consumer that wants to remember one remembers it
        // itself, which is what keeps a stale event from firing twice. Last tick's are kept
        // for one more, for the cables an action loop breaks on and nothing else.
        std::mem::swap(&mut self.actions, &mut self.late_actions);
        self.actions.clear();
        self.jumps.clear();
        self.held_pointer.retain(|p| graph.get(p.node).is_some());
        self.held_apart.retain(|p| graph.get(p.node).is_some());
        self.gather_held();
        let choice = self.main_input_choice.clone();
        let assets = match &self.offline {
            Some(film) => self.assets.with_reels(film.reels.clone()),
            None => self.assets.clone(),
        };
        if only.is_none() {
            for (node, touches) in &self.touches {
                for touch in touches {
                    self.sound.touch(*node, touch);
                }
            }
            let heard = &self.takes.heard;
            (self.sound).begin(graph, (&self.awake, heard), &assets, elapsed);
        }
        let measuring = self.laps.on();
        // Every figure here is on the thread's own CPU clock, as the `CPU nodes` row they sit
        // under is, so a node blocked off the CPU never outweighs the total.
        let started = measuring.then(meter::thread_cpu);
        let clip = self.transport.time_since(self.main_input_seen);
        self.main_input_seen = Some(self.transport.seen());
        self.tick_main_input(&assets, &choice, &clip);
        if let Some(started) = started {
            self.laps
                .main_input(meter::thread_cpu().saturating_sub(started));
        }

        // Action edges order this one too: an event is delivered inside the tick that fired
        // it, so a receiver has to run after its source.
        // Built once, read by every `maininput` node: that is what makes eight of them agree
        // about one signal. Borrowed from `main_input`, which nothing in the loop writes.
        let feed = MainInputFeed {
            frame: self.main_input.frame(),
            analysis: *self.main_input.analysis(),
            sample_rate: self.main_input.sample_rate(),
            gain: choice.gain,
            crossings: &self.main_input_crossings,
            config: choice.bands,
            thresholds: choice.levels,
            hears: self.main_input.hears(),
            beat: self.main_input.beat(),
        };
        // The pointer, read once for the whole walk for the same reason: two nodes framed
        // the same way must agree about where the hand is.
        let pointer = self.pointer.read();

        // A node nothing shown, on air or read needs is suspended: it does not tick. What it
        // published last is still in `uniforms` and `frames`, because the node is still in
        // the graph, and it is there again the moment something wakes it.
        //
        // A node that holds its input over ticks ahead of all of them: it publishes what it
        // held before anything reads it, a node that comes before it in a loop included. So does
        // a timeline, which has nothing cabled into what it plays and publishes the numbers of its
        // tags.
        let ahead = |id: &NodeId| {
            let node = graph.get(*id);
            node.is_some_and(|n| n.def.latches() || n.timeline().is_some())
        };
        let (ahead, rest): (Vec<NodeId>, Vec<NodeId>) =
            graph.tick_order().iter().partition(|id| ahead(id));
        let order = ahead.iter().copied().chain(rest);
        // What the ticks asked to write onto their own knobs — a roll, a scrub. Gathered across
        // the walk and applied after it, because writing one mid-walk would change the graph
        // the rest of the walk is reading.
        let mut control_writes = Vec::new();
        // And what they asked to write into their own values — a recording, when it stops.
        let mut value_writes = Vec::new();
        // And what they asked of the timelines, which are where they are until the walk is over.
        let mut commands = Vec::new();
        for id in order {
            if !self.awake.contains(&id) || only.is_some_and(|only| !only.contains(&id)) {
                continue;
            }
            let Some(node) = graph.get(id) else {
                continue;
            };
            let def = node.def;
            let started = measuring.then(meter::thread_cpu);
            // This node's own reading of the transport: the advance since it last ticked, which
            // is the whole gap for a node waking on a reopened tab.
            let own = (def.cpu.is_some() || def.timing.is_some()).then(|| {
                let time = self.transport.time_since(self.seen.get(&id).copied());
                self.seen.insert(id, self.transport.seen());
                time
            });
            // Where a node that moves with time is: running free, its Speed integrated here into
            // a playhead of its own; looping, the playhead at its pace where nothing is in
            // its Time. A node that draws reads it as a count published under each Time's key, a
            // CPU node through `TickContext::cycle`. See `nodes::timing`.
            let mut free = None;
            if let (Some(timing), Some(time)) = (def.timing, own) {
                let running = crate::nodes::timing::runs_free(node);
                let mut pace = running.then(|| self.paces.entry(id).or_default());
                for axis in timing.axes() {
                    let key = PortRef::new(id, axis.time);
                    let at = match pace.as_deref_mut() {
                        Some(pace) => {
                            let speed = crate::nodes::cpu::number(
                                graph,
                                &self.uniforms,
                                PortRef::new(id, axis.speed),
                            );
                            let at = pace.step(axis.index, speed, &time).to;
                            if axis.index == 0 {
                                free = Some(at);
                            }
                            Some(at * timing.pace_of(*axis))
                        }
                        None => graph
                            .source_of(key)
                            .is_none()
                            .then_some(time.playhead * timing.pace_of(*axis)),
                    };
                    if let Some(at) = at.filter(|_| def.cpu.is_none()) {
                        self.uniforms.insert(key, at);
                    }
                }
                if !running {
                    self.paces.remove(&id);
                }
            }
            let cue = match node.timeline() {
                Some(timeline) => Some(self.cue(id, timeline)),
                None => self.cue_of(id),
            };
            let mut ctx = TickContext::new(
                graph,
                &mut self.uniforms,
                &mut self.uniform_colors,
                &mut self.lists,
                &mut self.color_lists,
                &mut self.texts,
                &mut self.frames,
                &mut self.sims,
                &mut self.actions,
                &self.late_actions,
                &mut self.jumps,
                &self.held,
                &self.readbacks,
                &assets,
                &self.seeks,
                &self.touches,
                feed,
                pointer,
                &mut control_writes,
                &mut value_writes,
                &mut commands,
                now.step(limit),
                elapsed,
                now,
            );
            // The one CPU work a node with no `cpu` half has. Producers come first in this order,
            // so a chain of them settles in one frame.
            ctx.publish_duals(id);
            let Some(cpu) = &def.cpu else {
                if let Some(started) = started {
                    let took = meter::thread_cpu().saturating_sub(started);
                    self.laps.node(id, def.slug, took);
                }
                continue;
            };
            let state = self
                .cpu
                .entry(id)
                .or_insert_with(|| (def.slug, (cpu.create)()));
            ctx.time = own.unwrap_or(now);
            ctx.dt = ctx.time.step(limit);
            let mut ctx = ctx.running_free(id, free);
            if let Some(cue) = cue {
                ctx = ctx.cued(cue);
            }
            if let Some(heard) = self.sound.heard.get(&id) {
                ctx = ctx.hearing(heard);
            }
            if let Some(told) = self.sound.told.get(&id) {
                ctx = ctx.telling(*told);
            }
            // A film is made without a hand in it.
            if self.offline.is_none() {
                ctx = ctx.playing(&self.keys);
            }
            state.1.tick(id, &mut ctx);
            if let Some(recorded) = state.1.recorded() {
                self.events.reels.push((id, recorded));
            }
            if let Some(started) = started {
                let took = meter::thread_cpu().saturating_sub(started);
                self.laps.node(id, def.slug, took);
            }
        }
        // And is handed its input once every node has published this frame's. Every one of them,
        // on a tick of a few nodes too: those published again, and what one held is the frame's
        // last word.
        let inputs = crate::nodes::cpu::Inputs::new(graph, &self.uniforms, &self.lists);
        for id in ahead.into_iter().filter(|id| self.awake.contains(id)) {
            if let Some((_, state)) = self.cpu.get_mut(&id) {
                state.latch(id, &inputs);
            }
        }
        // After every node, so a sequencer's edge fired this tick lands this tick. None of
        // the three reads a control, so they are the same before the writes below as after.
        let decks = self.deck_claims(graph);
        let snaps = self.claims_on(graph, "snap");
        let fires = self.fires(graph);
        if only.is_none() {
            let fired = sound::Fired {
                actions: &self.actions,
                late: &self.late_actions,
                held: &self.held,
                before: &self.prev_held,
                jumps: &self.jumps,
            };
            self.sound.fire(graph, &fired);
        }
        drop(held);
        // Every knob a tick asked to move, moved — on this thread's graph, and on the
        // document a frame later through the same seam a MIDI knob's write crosses.
        for (target, value) in control_writes {
            let by_hand = self.held.iter().any(|p| p.node == target.node)
                || self.seeks.contains_key(&target.node);
            self.write_setting(target, value, !by_hand);
        }
        // And every value one wrote onto itself, the same way: on this thread's graph now,
        // and on the document through the bus a frame later.
        for (node, key, value) in value_writes {
            self.write_value(node, key, value);
        }
        for (timeline, command, at) in commands {
            let left = (self.transport.step() - at).max(0.0);
            (self.heads).cued(timeline, command, left, &self.graph, &mut self.transport);
        }
        // A seek is a place asked for once: every tick has now seen it, and a scrubber the
        // hand let go of must not keep dragging the clip back to where it let go.
        self.seeks.clear();
        self.touches.clear();
        if self.report {
            self.gather_report();
        }
        // The frame's reading of the buttons, closed where it was read: the next tick sees
        // edges and not levels.
        self.prev_held.clone_from(&self.held);
        if let Some(r) = &mut self.renderer {
            for node in snaps {
                r.request_snap(node);
            }
        }
        if !fires.is_empty() {
            self.events.fired.push(fires.into_iter().collect());
        }
        decks
    }

    /// Say what the tick that is over makes of the sound, and play it here where time is `stepped`.
    fn say_sound(&mut self, stepped: bool) {
        let awake = self.cpu.iter().filter(|(id, _)| self.awake.contains(id));
        let sounds: Vec<_> = awake.flat_map(|(_, (_, node))| node.sounds()).collect();
        let timelines = self.graph.iter().filter(|(_, n)| n.timeline().is_some());
        let volumes: HashMap<NodeId, f32> =
            timelines.map(|(id, _)| (id, self.volume_of(id))).collect();
        let tick = sound::Tick {
            graph: &self.graph,
            uniforms: &self.uniforms,
            lists: &self.lists,
            sounds: &sounds,
            volume: &|timeline| volumes.get(&timeline).copied().unwrap_or(0.0),
        };
        // A film goes on by its own frames, whatever the show was doing.
        let playing = self.transport.playing() || self.offline.is_some();
        self.sound.say(tick, self.clock.elapsed(), playing, stepped);
    }

    /// Every action port that fired on this tick, output and input alike.
    ///
    /// An output fires when it emitted a down. An input fires when something wired to it
    /// did, or when a finger went down on its button — the same two readings
    /// [`Self::claims_on`] takes of `Show on A`, generalized to every action port there is,
    /// because the throb an editor draws is the same fact wherever it happens.
    ///
    /// Gathered here rather than re-derived by the editor: the edge is against the previous
    /// tick, and the previous tick is this thread's.
    fn fires(&self, graph: &Graph) -> HashSet<PortRef> {
        let mut out = HashSet::new();
        for (port, events) in &self.actions {
            if events.iter().any(|e| e.is_down()) {
                out.insert(*port);
                out.extend(graph.targets_of(*port));
            }
        }
        out.extend(self.held.difference(&self.prev_held).copied());
        out
    }

    /// The Outputs whose action input `key` fired on this tick.
    ///
    /// The reading an Output has no `CpuNode` to take for itself: a button that went down
    /// since the last tick, or an edge arriving from something that did — a sequencer lane
    /// and a finger being the same thing to it.
    fn claims_on(&self, graph: &Graph, key: &'static str) -> Vec<NodeId> {
        graph
            .iter()
            .filter(|(_, n)| n.def.is_output)
            .map(|(id, _)| id)
            .filter(|id| self.fired_on(graph, PortRef::new(*id, key)))
            .collect()
    }

    /// Whether this action input saw a down on this tick, from a finger or from a cable.
    fn fired_on(&self, graph: &Graph, port: PortRef) -> bool {
        self.pressed_on(port) || self.arrived_on(graph, port)
    }

    /// The part of that a finger is, or a note bound to the button.
    fn pressed_on(&self, port: PortRef) -> bool {
        self.held.contains(&port) && !self.prev_held.contains(&port)
    }

    /// And the part a cable is.
    fn arrived_on(&self, graph: &Graph, port: PortRef) -> bool {
        graph.sources_of(port).any(|src| {
            let events = self.actions.get(&src);
            events.is_some_and(|es| es.iter().any(|e| e.is_down()))
        })
    }

    /// Put this tick's claims on the mix being rendered, so a cut reaches the audience on
    /// the tick it happened rather than on the editor's next frame.
    fn claim_decks(&mut self, claims: &[Claim]) {
        for (channel, output) in claims {
            match channel {
                Channel::A => self.decks.0 = *output,
                Channel::B => self.decks.1 = *output,
            }
        }
        // A deck whose Output left the graph is empty, on the tick it went. The editor does
        // the same to the project's mixer from its own side.
        if self.decks.0.is_some_and(|id| self.graph.get(id).is_none()) {
            self.decks.0 = None;
        }
        if self.decks.1.is_some_and(|id| self.graph.get(id).is_none()) {
            self.decks.1 = None;
        }
    }

    /// What a press or an event has done to the decks this tick.
    ///
    /// The two action inputs of an Output, read here because an Output has no `CpuNode` to
    /// read them: a button that went down since the last tick, or an edge arriving from
    /// something that did. **A press on an Output that the deck has takes it off again**, and an
    /// event only ever puts it there, so a lane that says it twice does not black the show.
    fn deck_claims(&self, graph: &Graph) -> Vec<Claim> {
        let mut claims = Vec::new();
        let decks = [
            ("show_a", Channel::A, self.decks.0),
            ("show_b", Channel::B, self.decks.1),
        ];
        for (id, _) in graph.iter().filter(|(_, n)| n.def.is_output) {
            for (key, channel, has) in decks {
                let port = PortRef::new(id, key);
                if self.arrived_on(graph, port) {
                    claims.push((channel, Some(id)));
                } else if self.pressed_on(port) {
                    claims.push((channel, (has != Some(id)).then_some(id)));
                }
            }
        }
        claims
    }

    /// Empty the MIDI queues and act on what was in them, at the top of the tick.
    ///
    /// **The message is applied on the tick it arrives**, whatever the editor is doing: a CC
    /// bound to a number control writes that control on this thread's graph, and a
    /// note bound to an action input holds and releases the same button a hand would. Every
    /// message also rides out on the snapshot, in the order it arrived, because the window's
    /// monitor and learning are the editor's and both want the whole stream.
    ///
    /// Nothing is driven while the editor is learning — a knob being taught a control must
    /// not also move whatever it moved a moment ago — or while a render is running, where the
    /// document is closed and the editor would refuse the command anyway. **A note-off is the
    /// exception to both**: a note held when a render starts would otherwise be a gate that
    /// never closes, and letting go of a key is never the thing either rule is guarding.
    fn take_midi(&mut self) {
        self.keys.moved.clear();
        let mut wires = Vec::new();
        for queue in &self.midi {
            wires.extend(queue.try_iter());
        }
        if wires.is_empty() {
            return;
        }
        let quiet = self.midi_learning || self.offline.is_some();
        for wire in wires {
            let (device, message, at) = match wire {
                crate::midi::Wire::Message(device, message, at) => (device, message, at),
                // A device that went away lets go of every note it held: the note-offs it
                // owes will never come. Never quiet, for the reason a note-off is not.
                crate::midi::Wire::Gone(device) => {
                    self.release_notes(|(from, _)| *from == device);
                    self.keys.gone(device);
                    continue;
                }
                crate::midi::Wire::Bend(hand, value) => {
                    self.keys.turn(hand, value);
                    continue;
                }
            };
            self.events.midi.push(message);
            self.keys.take(device, message, at, quiet);
            let Some(binding) = self.midi_map.get(message.trigger()) else {
                continue;
            };
            let held = (device, message.trigger());
            match (message.kind, binding.target) {
                (crate::midi::Kind::Control { value, .. }, Target::Port(target)) if !quiet => {
                    self.midi_control(target, value);
                }
                (
                    crate::midi::Kind::Control { value, .. },
                    target @ (Target::Balance | Target::Master),
                ) if !quiet => self.midi_fader(target, value),
                // A press of the mixer's: a CC holds it on at 64 and up, which is a toggle
                // button's 127 and 0 and a momentary one's hold; a note-on flips it.
                (crate::midi::Kind::Control { value, .. }, target) if !quiet => {
                    self.midi_switch(target, |_| value >= 64);
                }
                (crate::midi::Kind::Note { on: true, .. }, target)
                    if !quiet && target.is_switch() =>
                {
                    self.midi_switch(target, |on| !on);
                }
                (crate::midi::Kind::Note { on, .. }, Target::Port(target)) if on && !quiet => {
                    self.midi_note(target, held, true);
                }
                (crate::midi::Kind::Note { on: false, .. }, Target::Port(target)) => {
                    self.midi_note(target, held, false);
                }
                // A note on the fade or the Master is the plausible mistake a CC on a button is, and it
                // does the same thing: nothing, with its row still in the window.
                (crate::midi::Kind::Control { .. } | crate::midi::Kind::Note { .. }, _) => {}
            }
        }
    }

    /// Hold or release an action input from a note, counting **which** notes are holding it.
    ///
    /// Two notes bound to one target are two hands on one button: the first note-off must not
    /// let go while the other key is still down. Keyed by the trigger and the device rather
    /// than counted, so a controller that repeats a note-on does not leave the button held by
    /// a phantom, and a device that goes away takes only its own notes with it.
    fn midi_note(
        &mut self,
        target: PortRef,
        held: (crate::midi::Device, crate::midi::Trigger),
        down: bool,
    ) {
        let holding = self.midi_notes.entry(target).or_default();
        if down {
            holding.insert(held);
        } else {
            holding.remove(&held);
        }
        if holding.is_empty() {
            self.midi_notes.remove(&target);
            self.held_apart.remove(&target);
        } else {
            self.held_apart.insert(target);
        }
        self.gather_held();
    }

    /// Let go of every note that `which` names — every note, for the MIDI window's Release
    /// all; a device's, when it goes away — and of every action input left with none.
    fn release_notes(
        &mut self,
        which: impl Fn(&(crate::midi::Device, crate::midi::Trigger)) -> bool,
    ) {
        let mut freed = Vec::new();
        self.midi_notes.retain(|target, holding| {
            holding.retain(|held| !which(held));
            if holding.is_empty() {
                freed.push(*target);
            }
            !holding.is_empty()
        });
        for target in freed {
            self.held_apart.remove(&target);
        }
        self.gather_held();
    }

    /// Blackout or Freeze, switched by a message: `to` says what it becomes from what it is.
    /// Written on the mix this thread draws, so the show goes black on the tick the pad was
    /// hit, and carried to the editor's mixer as the fade is.
    fn midi_switch(&mut self, target: Target, to: impl Fn(bool) -> bool) {
        let (held, current) = match target {
            Target::Blackout => (&mut self.midi_blackout, &mut self.blackout),
            Target::Freeze => (&mut self.midi_freeze, &mut self.freeze),
            Target::Port(_) | Target::Balance | Target::Master => return,
        };
        let value = to(*current);
        RigWrite::write(held, current, value);
    }

    /// Whether a fader's message may move its control, under the preference, and the ghost
    /// mark it leaves when it may not. Every fader's last code is kept whatever the
    /// preference, so turning it on knows where each one is.
    fn takes_over(
        &mut self,
        target: Target,
        code: u8,
        current: f32,
        at: impl Fn(u8) -> f32,
    ) -> bool {
        let last = self.faders.insert(target, code);
        if !self.soft_takeover || picks_up(&at, last, code, current) {
            self.ghosts.remove(&target);
            return true;
        }
        self.ghosts.insert(target, at(code));
        false
    }

    /// One CC on one control: scale it into that control's own ends and write it.
    ///
    /// **The control's own range**, `nodes::control_range`, which is the instance's where it
    /// has one and the definition's otherwise — a speed narrowed to 0.9–1.1 gets the whole
    /// fader across that, which is the reason an instance may narrow a range at all.
    ///
    /// A binding onto something that is not a number does nothing. An action input bound to a
    /// CC is a plausible mistake and there is no sensible reading of a continuous value as a
    /// press; the row stays in the window, so what it names is visible rather than silently
    /// dropped.
    fn midi_control(&mut self, target: PortRef, value: u8) {
        let Some(node) = self.graph.get(target.node) else {
            return;
        };
        let Some(range) = crate::nodes::control_range(node.def, node, target.key) else {
            return;
        };
        // 0..127 across the range, linearly. A curve is a field on the binding that nothing
        // sets yet: see the proposal.
        let at = move |code: u8| range.min + f32::from(code) / 127.0 * (range.max - range.min);
        let current = match node.controls.get(target.key) {
            Some(ControlValue::Float(v)) => *v,
            _ => at(value),
        };
        if self.takes_over(Target::Port(target), value, current, at) {
            self.write_setting(target, Written::Number(at(value)), false);
        }
    }

    /// One CC on the fade or the Master: its low end at 0 and its high end at 127, written onto
    /// what this thread renders with, so the mix moves on the tick the fader did. It rides out
    /// on the snapshot for the editor to write into the mixer — not through the bus, because
    /// [moving the fade is playing, not editing](crate::mixer::Mixer) and never enters the undo
    /// history.
    fn midi_fader(&mut self, target: Target, value: u8) {
        let (range, current) = match target {
            Target::Master => (crate::mixer::MASTER, self.master),
            _ => (crate::mixer::BALANCE, self.balance),
        };
        let at = |code: u8| range.min + f32::from(code) / 127.0 * (range.max - range.min);
        if !self.takes_over(target, value, current, at) {
            return;
        }
        let (held, current) = match target {
            Target::Master => (&mut self.midi_master, &mut self.master),
            _ => (&mut self.midi_balance, &mut self.balance),
        };
        RigWrite::write(held, current, at(value));
    }

    /// Write one number control or `Runtime` option from this thread, and arrange for the
    /// document to catch up.
    ///
    /// The seam a bound MIDI knob and a tick's `write_control` and `write_option` all cross: the value lands on
    /// the graph this thread holds, so the world moves on the tick it was asked for, and
    /// rides out on the snapshot for [`crate::app::App`] to put through the command bus as
    /// the `SetControl` or `SetOption` a hand would have sent. A number is fitted to the
    /// control's own range, because that is what the editor will fit it to anyway.
    ///
    /// A number onto something that is not a number control does nothing, which is what a
    /// binding pointing at an action input means, and neither does a choice the option does not
    /// offer or one that would rebuild a shader. `fired` says an event down a cable asked.
    pub(crate) fn write_setting(&mut self, target: PortRef, value: Written, fired: bool) {
        let Some(node) = self.graph.get(target.node) else {
            return;
        };
        let value = match value {
            Written::Number(v) => {
                let Some(range) = crate::nodes::control_range(node.def, node, target.key) else {
                    return;
                };
                Written::Number(v.clamp(range.min, range.max))
            }
            Written::Choice(v) => {
                let runtime = (node.def.option(target.key))
                    .is_some_and(|o| o.kind == crate::nodes::OptionKind::Runtime);
                if !runtime || !crate::nodes::option_is_valid(node.def, target.key, v) {
                    return;
                }
                value
            }
        };
        let Some(published) = Setting::of(&self.graph, target, value) else {
            return;
        };
        // The first write after a graph arrives copies it, since the editor holds the same
        // one: pointer bumps and this node. Every write after that is in place, because the
        // tick has let go of its own handle and nothing else holds the copy.
        put(Arc::make_mut(&mut self.graph), target, value);
        if matches!(value, Written::Choice(_)) {
            self.sound.look_again();
        }
        // `published` is what the editor last said, taken on the **first** write only: every
        // write after it is against a value this thread put there, and a graph carrying that
        // value is a graph the editor has answered for.
        let owned = self.midi_owned.entry(target).or_insert(MidiWrite {
            published,
            value,
            fired,
        });
        owned.value = value;
        owned.fired = fired;
    }

    /// Write one of a node's own values from this thread, and arrange for the document to
    /// catch up.
    ///
    /// The seam [`Self::write_setting`] crosses, for the other half of what a tick can say
    /// about the document. It needs no reconciliation against a hand: a recording is written
    /// when a transport stops rather than every frame, so there is no stream of writes for a
    /// later edit to be buried under.
    pub(crate) fn write_value(
        &mut self,
        node: NodeId,
        key: &'static str,
        value: crate::graph::Value,
    ) {
        let declared = self
            .graph
            .get(node)
            .is_some_and(|n| n.def.value(key).is_some());
        if !declared {
            return;
        }
        if let Some(n) = Arc::make_mut(&mut self.graph).get_mut(node) {
            n.values.insert(key, value.clone());
        }
        self.events.values.push((node, key, value));
    }

    /// Take what every CPU node says about itself, so `ui/` never reaches into one.
    fn gather_report(&mut self) {
        self.notes.clear();
        self.faults.clear();
        self.scopes.clear();
        self.captions.clear();
        self.playheads.clear();
        for (id, (_, state)) in &self.cpu {
            if let Some(error) = state.error() {
                self.faults.insert(*id, error);
            }
            if let Some(text) = state.status() {
                self.notes.insert(
                    *id,
                    NodeNote {
                        text,
                        progress: state.progress(),
                    },
                );
            }
            if let Some(scope) = state.scope() {
                self.scopes.insert(*id, scope);
            }
            let caption = state.caption();
            if !caption.is_empty() {
                self.captions.insert(*id, caption);
            }
            if let Some(playhead) = state.playhead() {
                self.playheads.insert(*id, playhead);
            }
        }
        // What a hand is hearing it by is where it is, over what its Play has made of it.
        let previewed = self.sound.previewed();
        self.playheads
            .extend(previewed.and_then(|(node, told)| Some((node, told.place?))));
        for (id, why) in self.sound.faults() {
            self.faults.entry(id).or_insert(why);
        }
    }

    /// Every CPU node back to the state it was created in, and every published uniform and
    /// event forgotten with it, so the next tick is a first tick. Frames stay: a fresh node
    /// republishes its picture on that tick, and a texture that is still bound is not
    /// unbound for a frame in between.
    pub fn reset_cpu(&mut self) {
        for (_, state) in self.cpu.values_mut() {
            state.reset();
        }
        self.uniforms.clear();
        self.uniform_colors.clear();
        self.lists.clear();
        self.color_lists.clear();
        self.texts.clear();
        self.actions.clear();
        self.late_actions.clear();
        self.jumps.clear();
        // A reset node is born again on its next tick, and what was queued for the world it
        // had is not that world's.
        for sim in self.sims.values_mut() {
            sim.passes.clear();
        }
        self.notes.clear();
        self.faults.clear();
        self.scopes.clear();
        self.captions.clear();
        self.playheads.clear();
        // Every node is born again, and a node born takes the tick it is born on as its first:
        // a free-running one where the playhead puts it.
        self.seen.clear();
        self.paces.clear();
        // A reading from live play would feed an `autogain` on frame zero.
        self.readbacks.clear();
        self.thumbs.clear();
        self.main_input.rewind_sound();
    }

    /// Another project's graph arrived: every node's state, everything published, the plan,
    /// the decks and the renderer's Outputs and worlds go. Nothing ticks until the next
    /// [`Msg::Inputs`], since the last one named the old project's assets.
    fn replace_project(&mut self, project: u64) {
        self.project = project;
        self.close_recordings("the project closed");
        self.takes = takes::Takes::default();
        self.sound.rolling = None;
        // The show's own playhead back, before the timelines it was lent to are gone.
        self.heads.ask(None, &self.graph, &mut self.transport);
        self.heads.clear();
        // Its thread fades out what it was playing and ends.
        self.sound = sound::Sound::default();
        self.cpu.clear();
        self.reset_cpu();
        self.frames.clear();
        self.sims.clear();
        self.seeks.clear();
        self.touches.clear();
        self.held.clear();
        self.held_pointer.clear();
        self.held_apart.clear();
        self.prev_held.clear();
        self.events.forget_project();
        self.midi_owned.clear();
        self.midi_notes.clear();
        self.keys = crate::midi::Keys::default();
        self.ghosts.clear();
        self.faders.clear();
        self.awake.clear();
        self.plan = Plan::default();
        self.decks = (None, None);
        self.planned_decks = (None, None);
        if let Some(renderer) = &mut self.renderer {
            renderer.forget_project();
        }
    }

    /// The union of the two sources, which is what `tick` reads.
    ///
    /// **An action input takes many sources and the hand is one more of them.** The pointer's
    /// half is whatever the canvas drew this frame and is replaced wholesale; everything else
    /// — a note from a controller, a test, the agent-driven layer — is held apart and lives
    /// until it is let go. One set for both would mean whichever wrote last won, and the
    /// canvas writes last every frame.
    fn gather_held(&mut self) {
        self.held = self.held_pointer.union(&self.held_apart).copied().collect();
    }

    // ------------------------------------------------------------ the frame it draws

    /// The job this tick's plan describes, with the uniforms resolved and the textures
    /// every CPU node published attached.
    ///
    /// Resolved **here** rather than by the editor: a uniform number's value and a control's
    /// are both read out of state this thread owns, and resolving them on the frame thread
    /// would make every one of them a tick stale.
    pub fn job(&mut self) -> FrameJob {
        let graph = Arc::clone(&self.graph);
        let hold = self.offline.as_ref().is_some_and(offline::Render::holding);
        let clear = self
            .offline
            .as_ref()
            .is_some_and(offline::Render::wants_clear);
        // A supersampled render draws the Output it is rendering larger and nothing else
        // larger at all: the whole patch above it is evaluated at that size, which is what
        // makes the frame that comes back down clean rather than merely smoothed.
        let supersampled = self
            .offline
            .as_ref()
            .map(|r| (r.output(), r.scale()))
            .filter(|(_, scale)| *scale > 1);
        let drawing = self.drawing();
        // Nothing draws while a render holds, a pass included: the render's frames are the
        // only work the GPU is given.
        let (order, tags) = if hold {
            ((0..self.plan.outputs.len()).collect(), Vec::new())
        } else {
            (self.order(&drawing), self.tag_jobs(&drawing))
        };
        // The render's own, and the pictures nodes draw for themselves on the way to it.
        let mut larger: HashSet<NodeId> = HashSet::new();
        let mut stack: Vec<NodeId> = supersampled.iter().map(|(node, _)| *node).collect();
        while let Some(id) = stack.pop() {
            if larger.insert(id)
                && let Some(o) = self.plan.outputs.iter().find(|o| o.node == id)
            {
                stack.extend(o.pictures.iter().map(|p| p.node));
            }
        }
        // What a render draws, whose programs it waits for before it steps a frame
        // (`program_ready`).
        let rendered = self.rendered();
        // A producer before its consumers.
        let mut outputs = Vec::with_capacity(self.plan.outputs.len());
        for at in &order {
            let o = &mut self.plan.outputs[*at];
            let mode = match o.mode {
                Mode::Suspended => OutputMode::Suspended,
                // A render's hold draws nothing, but a program on its way to what the render
                // draws is handed over, so the frame it steps next is drawn with it.
                Mode::Idle | Mode::Draw { .. }
                    if hold && o.shader.is_some() && rendered.contains(&o.node) =>
                {
                    OutputMode::Idle
                }
                _ if hold => OutputMode::Suspended,
                Mode::Dark => OutputMode::Dark,
                Mode::Idle | Mode::Draw { .. } if !drawing.contains(&o.node) => OutputMode::Idle,
                Mode::Idle | Mode::Draw { .. } => OutputMode::Draw,
            };
            let scale = match supersampled {
                Some((_, scale)) if larger.contains(&o.node) => scale,
                _ => 1,
            };
            outputs.push(OutputJob {
                node: o.node,
                resolution: (o.resolution.0 * scale, o.resolution.1 * scale),
                scale,
                // One-shot: taken out of the plan on the tick it is sent. Not to a suspended
                // Output, a render's hold included, whose source the renderer ignores: it
                // waits in the plan for the first job that is not.
                shader: if mode == OutputMode::Suspended {
                    None
                } else {
                    o.shader.take()
                },
                source: o.source,
                mode,
                uniforms: Vec::new(),
                taps: o.taps,
                tags: o.tags.clone(),
                pictures: o.pictures.clone(),
                clear,
                layers: o.composed.then(|| {
                    let node = self.cpu.get(&o.node);
                    node.and_then(|(_, state)| state.layers().cloned())
                        .unwrap_or_default()
                }),
            });
        }
        let probes = self
            .plan
            .probes
            .iter_mut()
            .map(|p| ProbeJob {
                output: p.output,
                shader: p.shader.take(),
                source: p.source,
                uniforms: Vec::new(),
                taps: p.taps,
            })
            .collect::<Vec<_>>();
        self.drawn = outputs.iter().filter(|o| o.mode.draws()).count();
        for r in &mut self.recordings {
            let output = r.output();
            r.set_drawn(outputs.iter().any(|o| o.node == output && o.mode.draws()));
        }
        // Resolved after the walk above, because resolving borrows `self`.
        for (job, at) in outputs.iter_mut().zip(&order) {
            if job.mode.draws() {
                job.uniforms = self.resolve(&graph, &self.plan.outputs[*at].uniforms);
            }
        }
        let mut probes = probes;
        for (job, plan) in probes.iter_mut().zip(&self.plan.probes) {
            if drawing.contains(&plan.output) {
                job.uniforms = self.resolve(&graph, &plan.uniforms);
            }
        }
        let mut passes: Vec<PassJob> = self
            .plan
            .passes
            .iter_mut()
            .map(|p| PassJob {
                key: p.key,
                shader: p.shader.take(),
                source: p.source,
                resolution: p.resolution,
                // Nobody is looking at its thumbnails: only its measurements' square.
                region: (!p.shown).then_some(p.region),
                uniforms: Vec::new(),
                taps: p.taps,
                draws: p.draws(&drawing) && !hold,
            })
            .collect();
        for (job, plan) in passes.iter_mut().zip(&self.plan.passes) {
            if job.draws {
                job.uniforms = self.resolve(&graph, &plan.uniforms);
            }
        }
        let sources = self
            .frames
            .iter()
            // The Main Input's own picture rides in as one more source, under a port no node
            // owns, so the panel's preview is the ordinary blit and not a special case in
            // `render/`. Only while the panel is unfolded, because this is an upload.
            .chain(
                self.main_input
                    .frame()
                    .filter(|_| self.main_input_preview)
                    .map(|f| (&crate::maininput::PREVIEW, f)),
            )
            .map(|(port, f)| match self.plan.sampling.get(port) {
                Some(s) => SourceJob {
                    port: *port,
                    frame: Arc::clone(f),
                    wrap: s.wrap,
                    filter: s.filter,
                },
                None => SourceJob::new(*port, Arc::clone(f)),
            })
            .collect();
        // A simulation's passes are this tick's work and are run once, so the job takes
        // them; the shape stays, so a node that did not tick keeps its world and its picture.
        // While a render holds they wait for the job that draws the frame: a world steps on
        // the pictures of its own frame, not on what a clip's port still shows of the last.
        let mut sims: Vec<SimJob> = self
            .sims
            .iter_mut()
            .map(|(port, sim)| SimJob {
                port: *port,
                sim: Simulation {
                    passes: if hold {
                        Vec::new()
                    } else {
                        std::mem::take(&mut sim.passes)
                    },
                    ..sim.clone()
                },
                sampling: sim
                    .ports
                    .iter()
                    .filter_map(|(key, _)| {
                        let s = self.plan.sampling.get(&PortRef::new(port.node, key))?;
                        Some((*key, s.wrap, s.filter))
                    })
                    .collect(),
                inlets: Vec::new(),
            })
            .collect();
        // In the order the plan lists inlets, which is the graph's, so a world with inlets
        // steps after one whose picture it reads; the worlds with none first.
        sims.sort_by_key(|job| {
            self.plan
                .inlets
                .iter()
                .position(|i| i.node == job.port.node)
                .map_or(0, |at| at + 1)
        });
        // Each world's inlets, their uniforms resolved after the walk above, which borrows
        // `self`. A world's inlets are drawn on every tick it is in the job.
        for job in &mut sims {
            job.inlets = self
                .plan
                .inlets
                .iter()
                .filter(|i| i.node == job.port.node)
                .map(|i| InletJob {
                    name: i.name,
                    shader: Arc::clone(&i.shader),
                    source: i.source,
                    uniforms: self.resolve(&graph, &i.uniforms),
                    constant: i.constant,
                })
                .collect();
        }
        FrameJob {
            // The playhead's fraction of a second, which is all a shader reads of it, at the
            // same precision at every second of the show.
            time: crate::nodes::phasor::split(self.transport.playhead())[1],
            outputs,
            probes,
            passes,
            display: self.plan.display,
            mixer: crate::render::MixerJob {
                // The decks and the fade are the synth's; the size is the plan's.
                a: self.decks.0,
                b: self.decks.1,
                balance: self.balance,
                method: self.method,
                resolution: self.plan.mixer.resolution,
                master: self.master,
                blackout: self.blackout,
                freeze: self.freeze,
                screens: Arc::clone(&self.plan.screens),
            },
            sources,
            sims,
            tags,
            clips: Arc::clone(&self.clips),
        }
    }

    /// The Outputs this tick draws: the plan's own, and every one something has asked a
    /// picture of since the plan was built — a deck a press or an edge claimed inside a
    /// tick, the render, a picture the renderer wants — with what the plan says it
    /// needs, so the picture reads this tick's frames and readings.
    #[doc(hidden)]
    pub fn drawing(&self) -> HashSet<NodeId> {
        // **Pause freezes feedback**: on a tick the playhead stood still, an Output in a loop
        // draws only where a picture is asked of it — its first, a Snap, a save's thumbnail.
        // Everything else it would draw for, the tab, a deck or a window, sees its last frame.
        let still = self.transport.stood_still();
        let frozen: HashSet<NodeId> = self
            .plan
            .outputs
            .iter()
            .filter(|o| still && o.feeds_back)
            .map(|o| o.node)
            .collect();
        let mut drawing: HashSet<NodeId> = self
            .plan
            .outputs
            .iter()
            .filter(|o| o.mode.why().is_some())
            .map(|o| o.node)
            .filter(|node| !frozen.contains(node))
            .collect();
        let decks = [self.decks.0, self.decks.1];
        let render = self.offline.as_ref().map(offline::Render::output);
        // A recording's Output on the first tick of a slot, which is the tick its frame is
        // read back on: drawn as a deck is, so a paused loop holds its frame.
        let recorded: Vec<NodeId> = self
            .recordings
            .iter()
            .filter_map(record::Recording::asking)
            .collect();
        let pictured = |node: &NodeId| {
            let renderer = self.renderer.as_ref();
            render == Some(*node) || renderer.is_some_and(|r| r.wants_picture(*node))
        };
        for o in &self.plan.outputs {
            if pictured(&o.node) {
                drawing.insert(o.node);
                drawing.extend(o.needs.iter().copied());
            } else if (decks.contains(&Some(o.node)) || recorded.contains(&o.node))
                && !frozen.contains(&o.node)
            {
                drawing.insert(o.node);
                drawing.extend(o.needs.iter().filter(|n| !frozen.contains(n)).copied());
            }
        }
        // What the timelines and the tags show now, and are about to: each with what it needs, as
        // above, until none adds one.
        loop {
            let on = self.on_frame(&drawing);
            let outputs = self.plan.outputs.iter();
            let new: Vec<_> = outputs
                .filter(|o| on.contains(&o.node) && !drawing.contains(&o.node))
                .filter(|o| render.is_some() || !frozen.contains(&o.node))
                .collect();
            if new.is_empty() {
                break;
            }
            for o in new {
                drawing.insert(o.node);
                drawing.extend(o.needs.iter().filter(|n| !frozen.contains(n)).copied());
            }
        }
        if still && render.is_none() {
            let looped = self.looped(&drawing);
            drawing.retain(|node| !looped.contains(node) || pictured(node));
        }
        drawing
    }

    /// Turn each uniform provider into a concrete value, read fresh from the graph and from
    /// what this tick published.
    ///
    /// A color — a color control, or a color a CPU node published — is straight on the CPU
    /// and premultiplied here, the one place it enters a shader ([`alpha::premultiply`]). A
    /// number is an `f64` on the CPU and becomes an `f32` here, the same one place: split into
    /// a whole part and a fraction where a Time reads it ([`crate::nodes::phasor::split`]), and
    /// cast anywhere else, with an `f32`'s precision at its size.
    ///
    /// The name is an `Arc<str>` clone, not a new `String`: this runs for every uniform of
    /// every Output on every tick.
    fn resolve(
        &self,
        graph: &Graph,
        uniforms: &[(Arc<str>, UniformProvider)],
    ) -> Vec<(Arc<str>, UniformValue)> {
        uniforms
            .iter()
            .filter_map(|(name, provider)| {
                let value = match provider {
                    UniformProvider::Control { node, key, .. } => {
                        match graph.get(*node)?.controls.get(key)? {
                            ControlValue::Float(v) => UniformValue::Float(*v),
                            ControlValue::Color(v) => UniformValue::Vec4(alpha::premultiply(*v)),
                        }
                    }
                    UniformProvider::NodeTexture { node, port } => {
                        let port = PortRef::new(*node, port);
                        if graph.get(*node).is_some_and(|n| n.tag().is_some()) {
                            UniformValue::Tag(port)
                        } else {
                            UniformValue::NodeTexture(port)
                        }
                    }
                    UniformProvider::NodeUniform { node, port, ty } => {
                        let at = PortRef::new(*node, port);
                        match ty {
                            UniformType::Vec4 => UniformValue::Vec4(alpha::premultiply(
                                self.uniform_colors.get(&at).copied().unwrap_or([0.0; 4]),
                            )),
                            // The one place a number between nodes becomes an `f32`.
                            _ => UniformValue::Float(
                                self.uniforms.get(&at).copied().unwrap_or(0.0) as f32,
                            ),
                        }
                    }
                    UniformProvider::NodeCount { node, port } => {
                        let at = PortRef::new(*node, port);
                        let count = self.uniforms.get(&at).copied().unwrap_or(0.0);
                        UniformValue::Vec2(crate::nodes::phasor::split(count))
                    }
                    UniformProvider::NodeList { node, port }
                        if graph
                            .get(*node)
                            .and_then(|n| n.output(port))
                            .is_some_and(|p| p.ty == crate::graph::PortType::ListColor) =>
                    {
                        let at = PortRef::new(*node, port);
                        UniformValue::ColorList(self.color_lists.get(&at).map_or_else(
                            Vec::new,
                            |items| {
                                items
                                    .iter()
                                    .take(crate::nodes::list::CAP)
                                    .map(|c| alpha::premultiply(*c))
                                    .collect()
                            },
                        ))
                    }
                    UniformProvider::NodeList { node, port } => {
                        let at = PortRef::new(*node, port);
                        UniformValue::List(self.lists.get(&at).map_or_else(Vec::new, |items| {
                            items
                                .iter()
                                .take(crate::nodes::list::CAP)
                                .map(|v| *v as f32)
                                .collect()
                        }))
                    }
                    UniformProvider::Formula { node, code, index } => UniformValue::Float(
                        self.formulas.number(*node, *code, *index).unwrap_or(0.0) as f32,
                    ),
                    UniformProvider::Option { node, key } => {
                        let n = graph.get(*node)?;
                        let value = n.options.get(key).map_or("", |v| v.as_str());
                        UniformValue::Int(n.def.option(key)?.index_of(value))
                    }
                };
                Some((Arc::clone(name), value))
            })
            .collect()
    }

    /// **Test accessor.** One shader's uniforms, resolved against the graph this synth
    /// holds and what its last tick published.
    #[doc(hidden)]
    pub fn resolve_shader(&self, shader: &compile::Shader) -> Vec<(Arc<str>, UniformValue)> {
        let graph = Arc::clone(&self.graph);
        self.resolve(&graph, &providers(shader))
    }

    /// Draw one frame on the synth's context and publish what it drew, then take what the
    /// GPU read back.
    fn render(&mut self) {
        let job = self.job();
        self.laps.lap(Work::Job);
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        renderer.set_measuring(self.laps.on());
        renderer.draw(&job);
        drop(job);
        self.laps.lap(Work::Draw);
        self.laps.gpu(&renderer.take_gpu_spans());
        self.published = Arc::new(renderer.publish());
        self.live.set(Arc::clone(&self.published));
        self.laps.lap(Work::Publish);
        self.collect_readbacks();
        self.laps.lap(Work::Readbacks);
    }

    /// Route what each workspace pass read back: each tap slot to the node that owns it, and
    /// each thumbnail's words to its port.
    ///
    /// A measured node is measured in one pass, its workspace's, so its reading comes from
    /// there and nowhere else. A pass that did not report replaces nothing, so a measurement
    /// keeps its last value across a dropped frame rather than blinking to zero, and a
    /// thumbnail is taken only from the pass on screen, which draws them.
    fn collect_readbacks(&mut self) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        for (key, words) in renderer.take_passes() {
            let Some(pass) = self.plan.passes.iter().find(|p| p.key == key) else {
                continue;
            };
            for (i, node) in pass.tap_nodes.iter().enumerate() {
                let Some(slot) = words.get(i * compile::TAP_WORDS..(i + 1) * compile::TAP_WORDS)
                else {
                    continue;
                };
                let slot: [u32; compile::TAP_WORDS] = slot.try_into().expect("slice is TAP_WORDS");
                self.readbacks.insert(*node, slot);
            }
            if !pass.shown {
                continue;
            }
            for (i, (port, ty)) in pass.thumbs.iter().enumerate() {
                let at = pass.thumb_base + i * compile::THUMB_CELLS;
                let Some(cells) = words.get(at..at + compile::THUMB_CELLS) else {
                    continue;
                };
                self.thumbs.insert(
                    *port,
                    Arc::new(PortThumb {
                        number: *ty == crate::graph::PortType::VaryingNumber,
                        words: cells.to_vec(),
                    }),
                );
            }
        }
    }

    // ------------------------------------------------------------ what crosses out

    /// Fill the buffer this tick's snapshot goes in and hand it back.
    ///
    /// The cost is refcounts and small maps: a picture is an `Arc<Frame>`, a published
    /// texture is a handle, and the two gathered halves — the per-node report and the
    /// Status box's CPU lines — are only built while something is drawing them.
    fn publish(&mut self) {
        let clock = self.report_clock();
        self.seq += 1;
        let out = &mut *self.out;
        // A buffer filled before the project changed, which the editor may never have taken.
        if out.project != self.project {
            out.forget_project();
            out.project = self.project;
        }
        out.generation = self.generation;
        out.seq = self.seq;
        out.clock = clock;
        out.transport = self.transport.report();
        out.notes.clone_from(&self.notes);
        out.faults.clone_from(&self.faults);
        out.scopes.clone_from(&self.scopes);
        out.captions.clone_from(&self.captions);
        out.playheads.clone_from(&self.playheads);
        out.previewed = self.sound.previewed().map(|(node, _)| node);
        out.heads.clear();
        for (id, _) in self.graph.iter().filter(|(_, n)| n.timeline().is_some()) {
            let head = self.heads.head(id, &self.transport);
            out.heads.insert(id, head);
        }
        out.layers.clear();
        let layers = self
            .cpu
            .iter()
            .filter_map(|(id, (_, node))| Some((*id, node.layers()?)));
        out.layers.extend(layers.map(|(id, l)| (id, Arc::clone(l))));
        out.loud.clear();
        let loud = self.cpu.iter();
        out.loud
            .extend(loud.filter_map(|(id, (_, node))| Some((*id, node.loud()?))));
        out.traces.clear();
        out.curves.clear();
        out.samples.clear();
        out.pads.clear();
        out.tracks.clear();
        out.levels.clear();
        out.pucks.clear();
        out.gears.clear();
        if self.report {
            out.gears.extend(
                self.cpu
                    .iter()
                    .filter_map(|(id, (_, s))| Some((*id, s.gear()?))),
            );
            out.traces.extend(
                self.cpu
                    .iter()
                    .filter_map(|(id, (_, s))| Some((*id, s.trace()?.clone()))),
            );
            out.curves.extend(
                self.cpu
                    .iter()
                    .filter_map(|(id, (_, s))| Some((*id, s.curve()?))),
            );
            let samples = self.cpu.iter();
            out.samples
                .extend(samples.filter_map(|(id, (_, s))| Some((*id, s.sample()?))));
            let pads = self.cpu.iter();
            out.pads
                .extend(pads.filter_map(|(id, (_, s))| Some((*id, s.pads()?))));
            let tracks = self.cpu.iter();
            out.tracks
                .extend(tracks.filter_map(|(id, (_, s))| Some((*id, s.tracks()?))));
            let levels = self.cpu.iter();
            out.levels
                .extend(levels.filter_map(|(id, (_, s))| Some((*id, s.levels()?))));
            // A pad that is heard on the speakers alone.
            if let Some((node, told)) = self.sound.previewed()
                && let (Some(pads), Some(each)) = (out.pads.get_mut(&node), told.each)
            {
                for (pad, at) in pads.iter_mut().zip(each) {
                    pad.place = (at >= 0.0).then_some(at).or(pad.place);
                }
            }
            out.pucks.extend(
                self.cpu
                    .iter()
                    .filter_map(|(id, (_, s))| Some((*id, s.puck()?))),
            );
        }
        out.uniforms.clone_from(&self.uniforms);
        out.uniform_colors.clone_from(&self.uniform_colors);
        out.lists.clone_from(&self.lists);
        out.color_lists.clone_from(&self.color_lists);
        out.voices.clone_from(&self.sound.voices);
        out.texts.clone_from(&self.texts);
        out.frames.clone_from(&self.frames);
        out.actions.clone_from(&self.actions);
        out.held.clone_from(&self.held);
        out.readbacks.clone_from(&self.readbacks);
        out.thumbs.clone_from(&self.thumbs);
        out.cpu_lines.clear();
        out.cpu_reports.clear();
        if self.status {
            let mut ids: Vec<NodeId> = self.cpu.keys().copied().collect();
            ids.sort();
            for id in ids {
                let Some((slug, state)) = self.cpu.get(&id) else {
                    continue;
                };
                out.cpu_reports.insert(
                    id,
                    format!(
                        "error {:?} | status {:?} | debug {:?}",
                        state.error(),
                        state.status(),
                        state.debug()
                    ),
                );
                if let Some(line) = state
                    .error()
                    .or_else(|| state.status())
                    .or_else(|| state.debug())
                {
                    out.cpu_lines.push((id, format!("{slug}{id}"), line));
                }
            }
        }
        out.midi_learn_from = self.midi_learn_from;
        // The writes are the whole of what has not landed yet, in node order so two controls
        // reconcile the same way on every run.
        out.midi_writes.clear();
        out.midi_writes
            .extend(self.midi_owned.iter().map(|(target, w)| SettingWrite {
                target: *target,
                value: w.value,
                fired: w.fired,
            }));
        out.midi_writes
            .sort_by_key(|w| (w.target.node, w.target.key));
        out.midi_balance = self.midi_balance.map(|w| w.value);
        out.midi_master = self.midi_master.map(|w| w.value);
        out.midi_blackout = self.midi_blackout.map(|w| w.value);
        out.midi_freeze = self.midi_freeze.map(|w| w.value);
        out.midi_ghosts.clear();
        out.midi_ghosts
            .extend(self.ghosts.iter().map(|(t, v)| (*t, *v)));
        out.fade_seq = self.fade_seq;
        out.main_input = MainInputReport {
            video_status: self.main_input.video_status(&self.main_input_choice.video),
            audio_status: self.main_input.audio_status(&self.main_input_choice.audio),
            error: self.main_input.error().map(str::to_string),
            devices: self.main_input.devices().to_vec(),
            cameras: self.main_input.cameras().to_vec(),
            analysis: *self.main_input.analysis(),
            sample_rate: self.main_input.sample_rate(),
            hears: self.main_input.hears(),
            has_picture: self.main_input.frame().is_some(),
            position: self.main_input.position(),
        };
        out.published = Arc::clone(&self.published);
        // After the borrow of `out` is done with: both read the renderer, which is beside
        // it on `self`.
        self.out.render = self.render_report();
        self.out.offline = self.offline_report();
        self.out.recordings = self.record_report();
        self.out.roll = self.roll_progress();
        // Each taken off the renderer once, so each is an event.
        if let Some(r) = &mut self.renderer {
            let probes = r.take_probes();
            if !probes.is_empty() {
                self.events.probes.push(probes);
            }
            for thumbnail in r.take_thumbnails() {
                self.events.thumbnails.push(thumbnail);
            }
            for snap in r.take_snaps() {
                self.events.snaps.push(snap);
            }
        }
        self.events.copy_into(&mut self.out.events);
        self.laps.poll_process();
        self.out.phases = self.laps.report();
    }

    fn render_report(&mut self) -> RenderReport {
        let generation = self.plan.generation;
        let Some(renderer) = &mut self.renderer else {
            return RenderReport {
                plan_generation: generation,
                ..RenderReport::default()
            };
        };
        let outputs: Vec<NodeId> = self.plan.outputs.iter().map(|o| o.node).collect();
        RenderReport {
            has_gpu: true,
            plan_generation: self.plan.generation,
            drawn: self.drawn,
            errors: renderer.errors.clone(),
            gpu_times: outputs
                .iter()
                .filter_map(|id| Some((*id, renderer.gpu_time(*id)?)))
                .collect(),
            dropped_frames: outputs
                .iter()
                .map(|id| (*id, renderer.dropped_frames(*id)))
                .collect(),
            drops: renderer.all_drops(),
            gpu_waits: renderer.waits(),
            linking: outputs
                .iter()
                .copied()
                .filter(|id| renderer.is_linking(*id))
                .collect(),
            awaiting_shader: outputs
                .iter()
                .copied()
                .filter(|id| renderer.awaiting_shader(*id))
                .collect(),
            probe_awaiting: outputs
                .iter()
                .copied()
                .filter(|id| renderer.probe_awaiting(*id))
                .collect(),
            pass_awaiting: self
                .plan
                .passes
                .iter()
                .map(|p| p.key)
                .filter(|key| renderer.pass_awaiting(*key))
                .collect(),
        }
    }

    /// Take the snapshot this tick wrote, leaving an empty buffer for the next one.
    pub(crate) fn take_snapshot(&mut self) -> Box<Snapshot> {
        std::mem::take(&mut self.out)
    }

    /// Put the editor's old buffer back, to be written over, and let go of every event it
    /// says the editor has seen. The maps keep their capacity, so a tick allocates nothing it
    /// did not already allocate once.
    pub(crate) fn put_buffer(&mut self, mut buffer: Box<Snapshot>) {
        self.events.forget_seen(&buffer.events);
        // The spent buffer's pictures are a tick or more old, and every target they name is
        // held while they are: the newest is what it would be written over with anyway.
        buffer.published = Arc::clone(&self.published);
        self.out = buffer;
    }

    // ------------------------------------------------------------ the GPU half

    /// The slot every viewer outside the editor's pass reads, handed over before the first
    /// tick. See [`thread::Host::live`].
    pub fn publish_into(&mut self, live: Arc<Live>) {
        self.live = live;
    }

    /// The slot the pointer's two sources write into, handed over before the first tick.
    /// See [`thread::Host::pointer`].
    pub fn point_from(&mut self, pointer: Arc<crate::pointer::Feed>) {
        self.pointer = pointer;
    }

    /// Take the GPU this synth will draw on, and make the renderer on it.
    ///
    /// Called **on the thread that will own it**: the editor's device, asked of it with
    /// [`Gpu::for_synth`]. A test hands in a device of its own, and the offline render is
    /// driven through it with a real GPU and no eframe.
    pub fn attach_gpu(&mut self, gpu: Gpu) -> Result<(), String> {
        self.renderer = Some(Renderer::new(gpu)?);
        Ok(())
    }

    /// Let go of the renderer and everything it holds, which wgpu frees once the GPU is done
    /// with it.
    pub fn destroy_gpu(&mut self) {
        self.renderer = None;
    }

    // ------------------------------------------------------------ test accessors

    /// What a timeline laid together on the last tick, for tests.
    pub fn layers(&self, node: NodeId) -> Option<&Arc<crate::timeline::Layers>> {
        self.cpu.get(&node)?.1.layers()
    }

    /// Everything one CPU node reports, for diagnostics. The same line the Status box
    /// gathers, asked for one node at a time.
    pub fn cpu_report(&self, node: NodeId) -> String {
        match self.cpu.get(&node) {
            Some((_, state)) => format!(
                "error {:?} | status {:?} | debug {:?}",
                state.error(),
                state.status(),
                state.debug()
            ),
            None => "no cpu state".to_string(),
        }
    }

    /// The clock as the snapshot reports it, read straight off it where the synth is on this
    /// thread.
    pub fn report_clock(&self) -> ClockReport {
        ClockReport {
            ticks: self.clock.ticks(),
            dt: self.clock.dt(),
            elapsed: self.clock.elapsed(),
        }
    }

    /// **Test accessor.** The simulation a node last published on one of its ports: its shape,
    /// its numbers and the steps it has taken, with the passes the last frame job took.
    #[doc(hidden)]
    pub fn simulation(&self, port: PortRef) -> Option<&Simulation> {
        self.sims.get(&port)
    }

    /// **Test accessor.** A port's thumbnail as though its pass had drawn it, for a host with
    /// no renderer: published from the next tick on, until a plan no longer thumbnails the
    /// port.
    #[doc(hidden)]
    pub fn put_thumb(&mut self, port: PortRef, thumb: PortThumb) {
        self.thumbs.insert(port, Arc::new(thumb));
    }

    /// **Test accessor.** What the viewers were handed on the last tick.
    #[doc(hidden)]
    pub fn published(&self) -> &Published {
        &self.published
    }

    /// **Test accessor.** What a simulation holds on the GPU right now, read back and waited
    /// for. `None` without a renderer, or before the simulation's first frame job.
    #[doc(hidden)]
    pub fn read_simulation(&mut self, port: PortRef) -> Option<crate::render::SimReadback> {
        self.renderer.as_ref()?.read_simulation(port)
    }

    /// **A bench's.** See [`Renderer::profile_passes`].
    #[doc(hidden)]
    pub fn profile_passes(&mut self, on: bool) {
        if let Some(r) = &mut self.renderer {
            r.profile_passes(on);
        }
    }

    /// **A bench's.** See [`Renderer::pass_times`].
    #[doc(hidden)]
    pub fn pass_times(&self) -> Option<crate::render::PassTimes> {
        self.renderer.as_ref()?.pass_times()
    }

    /// **Test accessor.** Leave this Output's link in flight unfinished until let go.
    #[doc(hidden)]
    pub fn hold_link(&mut self, node: NodeId, hold: bool) {
        if let Some(r) = &mut self.renderer {
            r.hold_link(node, hold);
        }
    }

    /// **Test accessor.** An Output's latest frame as RGBA8, rows bottom first, read back
    /// and waited for. `None` without a renderer, or for an Output it has never been handed.
    #[doc(hidden)]
    pub fn read_output(&self, node: NodeId) -> Option<(u32, u32, Vec<u8>)> {
        let (width, height, halves) = self.renderer.as_ref()?.read_output(node)?;
        Some((
            width,
            height,
            crate::render::readback::half_to_rgba8(&halves),
        ))
    }

    /// The transport as it stands.
    pub fn transport_report(&self) -> crate::transport::Report {
        self.transport.report()
    }

    /// The clock a test drives, and the one `clock::Stepper` swaps its own into. Reachable
    /// only while the synth is inline, which is where a test drives a clock.
    pub fn clock_mut(&mut self) -> &mut Clock {
        &mut self.clock
    }
}

#[cfg(test)]
mod tests {
    use super::picks_up;

    /// A fader across 0 to 127 in the control's own units, one code a unit.
    fn at(code: u8) -> f32 {
        f32::from(code)
    }

    #[test]
    fn a_first_message_takes_over_only_near() {
        assert!(picks_up(at, None, 64, 64.0), "on it");
        assert!(picks_up(at, None, 63, 64.0), "a code away");
        assert!(
            !picks_up(at, None, 10, 64.0),
            "far away, with no last code to cross from"
        );
    }

    #[test]
    fn a_fader_takes_over_once_it_passes_the_control() {
        assert!(!picks_up(at, Some(10), 40, 64.0), "short of it");
        assert!(picks_up(at, Some(40), 90, 64.0), "over it on the way up");
        assert!(picks_up(at, Some(90), 30, 64.0), "and on the way down");
    }

    #[test]
    fn a_fader_the_control_still_follows_goes_on_driving_it() {
        assert!(
            picks_up(at, Some(64), 100, 64.0),
            "the control is where it was left"
        );
    }
}

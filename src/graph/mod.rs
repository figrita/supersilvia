// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pure graph data. No GPU, no egui, no code generation.
//!
//! Connection rules, in one place:
//!
//! - Types must match exactly, with one exception: a `UniformNumber` output feeds a
//!   `VaryingNumber` input for free, since one number broadcast over every pixel is a
//!   uniform. Everything else that would change a value's kind is a node.
//! - A **data** input takes at most one connection. Connecting to an occupied input replaces
//!   what was there, which is what dragging a new cable onto a full port does.
//! - **Action** connections are many-to-many: one output may trigger many inputs, and one
//!   input may be triggered by many outputs.
//! - Data edges may not form a cycle. Action edges may not connect a node to itself, but are
//!   otherwise unconstrained — they are CPU events, not values, and do not feed the compiler.
//! - A **dual** port's type is not its own. `PortDef::dual` marks a port whose effective type
//!   the graph decides. A dual node runs at the highest rate its dual inputs bring, ordered
//!   uniform < list < sound < varying: its outputs are `UniformNumber` while every input resolves to a
//!   uniform number, `ListNumber` while one carries a list and none a field, and the field
//!   otherwise. Its inputs are lists in list mode, and `UniformNumber` in uniform mode while
//!   the node is **pinned** — a flip would leave a field feeding something that reads a
//!   uniform number or a list. The instance's `PortDef::ty` *is* that answer, recomputed
//!   here after every structural change, so the compiler and the canvas read the type they
//!   already read. A field onto a pinned input is an ordinary `TypeMismatch`: a field does
//!   not feed a `UniformNumber` input, and the port draws the type a cable may bring. A list
//!   lands on a dual input whose `PortDef::takes_list` says so, and a list and a field into
//!   one node at once is refused at the second cable, since the node cannot be both. A sound is
//!   the same again: one cabled in makes the node a sound, where `PortDef::takes_sound` says it
//!   may be, and never with a field beside it. A list beside it is an item to each voice.

pub mod axes;
mod names;
pub mod node;
mod order;
pub mod port;
pub mod workspace;

pub use axes::{Axes, Axis, Plane};
pub use node::{ControlRange, ControlValue, Node, PAINTING_FOLDER, Painting, Point, Value};
pub use port::{
    ConnectError, Connection, GATE, Kind, NOTES, PITCH, PortDef, PortRef, PortType, Rate, VELOCITY,
};
pub use workspace::{LayoutMode, Workspace, WorkspaceId, WorkspaceKind};

use crate::formula::Formula;
use crate::nodes::NodeDef;
use crate::timeline::automation::Automation;
use crate::timeline::hits::Hits;
use crate::timeline::notes::Notes;
use crate::timeline::tag::Of;
use crate::timeline::{RowId, Timeline};
use emath::Pos2;
pub use names::TagName;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};

/// Node identity: one stable integer per node per project, never reused.
///
/// It is the *only* identity a node has. It appears in generated WGSL names, in the
/// accessibility tree, and in save files, and undo re-inserts a removed node under the same
/// one — which is what lets a command recorded before a deletion still address the node
/// after it is restored.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct NodeId(pub u32);

impl std::fmt::Display for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// How a cable's value travels, fixed by its source port when the cable is made.
///
/// Stored on the index entry so a walk filters each edge without looking its port up. A
/// dual port's flip keeps it, since every type it takes is data and whether it is delayed is
/// its definition's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// An event: ordered by the tick, invisible to the compiler and the cycle check.
    Action,
    /// This frame's value: a dependency for ordering and for termination.
    Immediate,
    /// Last frame's value: a dependency for ordering only, so a loop through one is feedback.
    Delayed,
}

impl Flow {
    fn of(port: &PortDef) -> Self {
        match (port.ty.is_data(), port.delayed) {
            (false, _) => Self::Action,
            (true, false) => Self::Immediate,
            (true, true) => Self::Delayed,
        }
    }

    fn is_data(self) -> bool {
        self != Self::Action
    }

    fn is_immediate(self) -> bool {
        self == Self::Immediate
    }
}

/// One cable as the index holds it: its two ends and how its value travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cable {
    pub from: PortRef,
    pub to: PortRef,
    flow: Flow,
}

impl Cable {
    fn is(&self, c: &Connection) -> bool {
        self.from == c.from && self.to == c.to
    }
}

/// Every cable, in the order it was made, and indexed by the node at each end.
///
/// The list is what the file writes and the compiler walks; the two maps answer *what feeds
/// this port* and *what does this port feed* without a scan, and are what every traversal
/// walks. **Kept, not derived**: `link` and every unlink write the list and the maps together.
/// One `Arc` holds all three, so a clone shares them and an edit copies them once.
#[derive(Debug, Clone, Default)]
struct Cables {
    list: Vec<Connection>,
    /// The cables into each node's inputs, keyed by the consumer, in the order they were made.
    into: HashMap<NodeId, Vec<Cable>>,
    /// The cables out of each node's outputs, keyed by the producer, in the order they were
    /// made.
    out_of: HashMap<NodeId, Vec<Cable>>,
}

impl Cables {
    fn push(&mut self, c: Connection, flow: Flow) {
        self.list.push(c);
        let cable = Cable {
            from: c.from,
            to: c.to,
            flow,
        };
        self.into.entry(c.to.node).or_default().push(cable);
        self.out_of.entry(c.from.node).or_default().push(cable);
    }

    /// Remove every cable `doomed` picks, from the list and both maps. Returns them in list
    /// order.
    fn remove_where(&mut self, doomed: impl Fn(&Connection) -> bool) -> Vec<Connection> {
        let (removed, kept): (Vec<_>, Vec<_>) = self.list.iter().partition(|c| doomed(c));
        self.list = kept;
        for c in &removed {
            Self::unindex(&mut self.into, c.to.node, c);
            Self::unindex(&mut self.out_of, c.from.node, c);
        }
        removed
    }

    fn unindex(map: &mut HashMap<NodeId, Vec<Cable>>, node: NodeId, c: &Connection) {
        if let Some(cables) = map.get_mut(&node) {
            cables.retain(|x| !x.is(c));
            if cables.is_empty() {
                map.remove(&node);
            }
        }
    }

    /// Work the flow of every cable out of `id` out again from `node`'s ports. A cable whose
    /// port the node does not have carries nothing a data walk follows.
    fn reflow(&mut self, id: NodeId, node: &Node) {
        let flow = |c: &Cable| node.output(c.from.key).map_or(Flow::Action, Flow::of);
        let consumers: Vec<NodeId> = self.leaving(id).iter().map(|c| c.to.node).collect();
        for c in self.out_of.get_mut(&id).into_iter().flatten() {
            c.flow = flow(c);
        }
        for consumer in consumers {
            for c in self.into.get_mut(&consumer).into_iter().flatten() {
                if c.from.node == id {
                    c.flow = flow(c);
                }
            }
        }
    }

    /// The cables into one node.
    fn entering(&self, node: NodeId) -> &[Cable] {
        self.into.get(&node).map_or(&[], Vec::as_slice)
    }

    /// The cables out of one node.
    fn leaving(&self, node: NodeId) -> &[Cable] {
        self.out_of.get(&node).map_or(&[], Vec::as_slice)
    }
}

/// Where one end of a cable drag reaches over immediate data edges: every node a cable from
/// it could not land on without closing a loop.
///
/// A drag pins one end and asks the cycle question once per candidate port, every time
/// about that end, so the canvas walks it once and keeps this for the drag.
/// [`Graph::can_connect_within`] answers from it while the graph holds the cables it was
/// walked over, and walks the graph itself otherwise.
#[derive(Debug, Clone)]
pub struct Reach {
    /// The port the drag started on.
    end: PortRef,
    /// True where `end` is an output, so the set is upstream of it; downstream otherwise.
    upstream: bool,
    nodes: HashSet<NodeId>,
    /// The cables it was walked over. Held rather than compared by address, so a freed list
    /// cannot come back at the same one.
    cables: Arc<Cables>,
}

impl Reach {
    /// Was this walked from `end`, over the cables `graph` holds?
    pub fn is_current(&self, graph: &Graph, end: PortRef) -> bool {
        self.end == end && Arc::ptr_eq(&self.cables, &graph.cables)
    }

    /// Can `start` reach `goal`? Answered only where the pinned end is the one this was
    /// walked from.
    fn answers(&self, start: NodeId, goal: NodeId) -> Option<bool> {
        let (pinned, other) = if self.upstream {
            (goal, start)
        } else {
            (start, goal)
        };
        (pinned == self.end.node).then(|| other == pinned || self.nodes.contains(&other))
    }
}

/// The document: every node, every cable, every workspace.
///
/// **Shared, not copied.** Each node is an `Arc<Node>`, and the cables with their index and
/// the workspace list are behind an `Arc` of their own, so a clone is pointer bumps and a
/// write to one node copies that node alone, through `Arc::make_mut`. The editor, every undo
/// step and the synth hold graphs as `Arc<Graph>`, which is why it is `Sync`: the two orders
/// are `OnceLock`. See docs/architecture.md, *The two channels*.
#[derive(Debug, Clone)]
pub struct Graph {
    /// Ordered by id, so iteration and the topological seed are deterministic without
    /// anyone having to sort.
    nodes: BTreeMap<NodeId, Arc<Node>>,
    cables: Arc<Cables>,
    /// Next id to hand out. Monotonic per project; never rewound, so an id is never reused
    /// even after the node holding it is deleted — and a graph an undo restores takes the
    /// higher of its own counter and the one it replaces.
    next_id: u32,
    /// The two orders, cleared together by any structural change. `OnceLock` so a query
    /// stays `&self`; a clone shares a built one, which is exact because each is a function
    /// of the nodes and cables the clone shares.
    topo: OnceLock<Arc<[NodeId]>>,
    tick_topo: OnceLock<Arc<order::TickOrder>>,
    /// Every workspace, in project order. Never empty.
    workspaces: Arc<Vec<Workspace>>,
    /// Next workspace id to hand out. Monotonic per project, like `next_id`.
    next_workspace_id: u32,
    /// Inside a bulk change: see [`Graph::begin_bulk`].
    bulk: bool,
}

/// The name a graph's first workspace carries.
const FIRST_WORKSPACE: &str = "Workspace 1";

impl Default for Graph {
    /// A graph always has a workspace, so a node always has one to land on.
    fn default() -> Self {
        let mut graph = Self {
            nodes: BTreeMap::new(),
            cables: Arc::default(),
            next_id: 0,
            topo: OnceLock::new(),
            tick_topo: OnceLock::new(),
            workspaces: Arc::default(),
            next_workspace_id: 0,
            bulk: false,
        };
        graph.add_workspace(FIRST_WORKSPACE.to_string(), WorkspaceKind::Video);
        graph
    }
}

/// The id after `last`, or, where `last` is the largest there is, the largest nothing has
/// `taken`. No project counts that far, but a file can say it has.
pub(crate) fn free_after(last: u32, taken: impl Fn(u32) -> bool) -> u32 {
    last.checked_add(1)
        .or_else(|| (1..=u32::MAX).rev().find(|id| !taken(*id)))
        .expect("a graph holds fewer nodes than there are ids")
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    // ---------------------------------------------------------------- nodes

    /// Add a node on a set of workspaces.
    ///
    /// The set is filtered to live workspaces and falls back to the default one, so a node
    /// is on a workspace by construction rather than by anyone remembering to put it there.
    pub fn add_node(
        &mut self,
        def: &'static NodeDef,
        pos: Pos2,
        inputs: Vec<PortDef>,
        outputs: Vec<PortDef>,
        workspaces: BTreeSet<WorkspaceId>,
    ) -> NodeId {
        let id = self.free_node_id();
        self.insert_node(
            id,
            Node {
                def,
                pos,
                workspaces,
                inputs,
                outputs,
                dragged_width: None,
                dragged_height: None,
                controls: HashMap::new(),
                values: BTreeMap::new(),
                options: BTreeMap::new(),
                collapsed: false,
                axes: BTreeMap::new(),
            },
        );
        id
    }

    /// The id the next new node takes, which [`Graph::insert_node`] then moves the counter to.
    pub fn free_node_id(&self) -> NodeId {
        NodeId(free_after(self.next_id, |id| {
            self.nodes.contains_key(&NodeId(id))
        }))
    }

    /// The node id counter, for the project file to carry. A project reopened with a
    /// rewound counter would hand a new node an id another file still names.
    pub fn next_node_id(&self) -> u32 {
        self.next_id
    }

    /// Carry the counter forward to at least `next`. Loading a project, and nothing else.
    ///
    /// It only ever moves forward, so a file naming a lower one cannot make an id reusable.
    pub fn set_next_node_id(&mut self, next: u32) {
        self.next_id = self.next_id.max(next);
    }

    /// Carry both id counters forward to at least `other`'s. What undo and redo do to the
    /// graph they restore, so an id handed out after that graph was taken is never handed
    /// out again.
    ///
    /// Writes nothing, and so copies nothing, where this graph's counters are the higher.
    pub fn carry_counters(this: &mut Arc<Self>, other: &Self) {
        if this.next_id >= other.next_id && this.next_workspace_id >= other.next_workspace_id {
            return;
        }
        let graph = Arc::make_mut(this);
        graph.next_id = graph.next_id.max(other.next_id);
        graph.next_workspace_id = graph.next_workspace_id.max(other.next_workspace_id);
    }

    /// Leave every heading open or closed as it is in `other`, on the nodes both hold. What
    /// undo and redo do to the graph they restore, since folding a section is no edit.
    ///
    /// Writes nothing, and so copies nothing, where the two agree.
    pub fn carry_folds(this: &mut Arc<Self>, other: &Self) {
        let mut moved = Vec::new();
        for (id, node) in this.iter().filter(|(id, _)| !this.shares_node(other, *id)) {
            let Some(now) = other.get(id) else { continue };
            for option in node.def.options.iter().filter(|o| o.heading) {
                match now.options.get(option.key) {
                    Some(v) if node.options.get(option.key) != Some(v) => {
                        moved.push((id, option.key, v.clone()));
                    }
                    _ => {}
                }
            }
        }
        if moved.is_empty() {
            return;
        }
        let graph = Arc::make_mut(this);
        for (id, key, value) in moved {
            if let Some(node) = graph.get_mut(id) {
                node.options.insert(key, value);
            }
        }
    }

    /// Put a node back under an id it already had. Undo of a removal, and loading a file:
    /// `add_node` is how a *new* node arrives.
    ///
    /// `next_id` still only moves forward, so restoring an old node cannot collide with one
    /// added after it.
    pub fn insert_node(&mut self, id: NodeId, mut node: Node) {
        self.next_id = self.next_id.max(id.0);
        node.workspaces.retain(|w| self.has_workspace(*w));
        if node.workspaces.is_empty() {
            node.workspaces.insert(self.default_workspace());
        }
        self.invalidate();
        // Over a node already here, the cables out of it travel as the new ports say.
        if !self.cables.leaving(id).is_empty() {
            Arc::make_mut(&mut self.cables).reflow(id, &node);
        }
        self.nodes.insert(id, Arc::new(node));
        self.recompute_effective_types(&[id]);
    }

    /// Remove a node and every connection touching it.
    pub fn remove_node(&mut self, id: NodeId) -> Option<Arc<Node>> {
        let node = self.nodes.remove(&id)?;
        // Before the edges go: afterwards there is nothing left to walk, and a consumer that
        // has just lost its source is exactly what needs recomputing.
        let consumers: Vec<NodeId> = self.cables.leaving(id).iter().map(|c| c.to.node).collect();
        self.unlink_where(|c| c.from.node == id || c.to.node == id);
        self.invalidate();
        self.recompute_effective_types(&consumers);
        Some(node)
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id).map(AsRef::as_ref)
    }

    /// One node to keep, as it is now, whatever an edit makes of it.
    pub fn shared(&self, id: NodeId) -> Option<&Arc<Node>> {
        self.nodes.get(&id)
    }

    /// One node to write. Where another graph still shares it — an undo step, the synth's
    /// copy — this copies that node and nothing else.
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        // Control values and position do not affect topology, so the topo cache stands.
        self.nodes.get_mut(&id).map(Arc::make_mut)
    }

    /// Is this node the very allocation `other` holds under the same id? What says an edit
    /// left it alone, and what the undo ring's byte budget counts by.
    pub fn shares_node(&self, other: &Self, id: NodeId) -> bool {
        match (self.nodes.get(&id), other.nodes.get(&id)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Is the cable list the very allocation `other` holds? True across any edit that made
    /// or broke no cable.
    pub fn shares_connections(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cables, &other.cables)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.nodes.iter().map(|(id, node)| (*id, node.as_ref()))
    }

    // ---------------------------------------------------------------- workspaces

    /// Every workspace, in project order.
    pub fn workspaces(&self) -> &[Workspace] {
        &self.workspaces
    }

    pub fn workspace(&self, id: WorkspaceId) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }

    /// One workspace to write. The list is shared with the graph before the edit until the
    /// first write, which copies the list and not the nodes.
    fn workspace_mut(&mut self, id: WorkspaceId) -> Option<&mut Workspace> {
        if !self.has_workspace(id) {
            return None;
        }
        Arc::make_mut(&mut self.workspaces)
            .iter_mut()
            .find(|w| w.id == id)
    }

    pub fn has_workspace(&self, id: WorkspaceId) -> bool {
        self.workspaces.iter().any(|w| w.id == id)
    }

    /// The first workspace in project order. A graph always has one.
    pub fn default_workspace(&self) -> WorkspaceId {
        self.workspaces
            .first()
            .expect("a graph always has at least one workspace")
            .id
    }

    /// The workspace id counter, for the file to carry: a reopened project carries on where
    /// it left off rather than reissuing an id a node still names.
    pub fn next_workspace_id(&self) -> u32 {
        self.next_workspace_id
    }

    /// Append a workspace and return its id.
    pub fn add_workspace(&mut self, name: String, kind: WorkspaceKind) -> WorkspaceId {
        let id = WorkspaceId(free_after(self.next_workspace_id, |id| {
            self.has_workspace(WorkspaceId(id))
        }));
        // The counter only moves forward.
        self.next_workspace_id = self.next_workspace_id.max(id.0);
        Arc::make_mut(&mut self.workspaces).push(Workspace {
            id,
            name,
            kind,
            blurb: String::new(),
            layout: LayoutMode::default(),
        });
        id
    }

    /// A workspace's one-line blurb. Document data, saved in that workspace's own file.
    pub fn set_blurb(&mut self, id: WorkspaceId, blurb: String) -> bool {
        let Some(workspace) = self.workspace_mut(id) else {
            return false;
        };
        workspace.blurb = blurb;
        true
    }

    pub fn rename_workspace(&mut self, id: WorkspaceId, name: String) -> bool {
        let Some(workspace) = self.workspace_mut(id) else {
            return false;
        };
        workspace.name = name;
        true
    }

    /// Move a workspace to an index in project order. The index is clamped to the end.
    pub fn move_workspace(&mut self, id: WorkspaceId, to: usize) -> bool {
        let Some(from) = self.workspaces.iter().position(|w| w.id == id) else {
            return false;
        };
        let to = to.min(self.workspaces.len() - 1);
        let workspaces = Arc::make_mut(&mut self.workspaces);
        let workspace = workspaces.remove(from);
        workspaces.insert(to, workspace);
        true
    }

    /// Nodes that would be left on no workspace if this one went.
    pub fn nodes_only_on(&self, id: WorkspaceId) -> Vec<NodeId> {
        self.nodes
            .iter()
            .filter(|(_, n)| n.workspaces.len() == 1 && n.workspaces.contains(&id))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Remove a workspace, every node left on none, and every cable touching those nodes.
    ///
    /// Returns the nodes that went with it. `None` means nothing was removed: the id names
    /// no workspace, or it is the last one, which cannot go because a node has to be
    /// somewhere.
    pub fn remove_workspace(&mut self, id: WorkspaceId) -> Option<Vec<NodeId>> {
        if self.workspaces.len() < 2 || !self.has_workspace(id) {
            return None;
        }
        Arc::make_mut(&mut self.workspaces).retain(|w| w.id != id);
        let orphans = self.nodes_only_on(id);
        // Only the nodes that were on it: every other node stays shared.
        for node in self.nodes.values_mut() {
            if node.workspaces.contains(&id) {
                Arc::make_mut(node).workspaces.remove(&id);
            }
        }
        for node in &orphans {
            self.remove_node(*node);
        }
        Some(orphans)
    }

    /// Replace the workspace list wholesale. Loading a file, and nothing else.
    ///
    /// An empty list is ignored: a graph with no workspace has nowhere to put a node.
    pub fn set_workspaces(&mut self, workspaces: Vec<Workspace>, next_id: u32) {
        let Some(highest) = workspaces.iter().map(|w| w.id.0).max() else {
            return;
        };
        self.next_workspace_id = next_id.max(highest);
        self.workspaces = Arc::new(workspaces);
    }

    /// Every node shown on one workspace, in id order.
    ///
    /// The canvas draws exactly this, and the auto-arrange places exactly this: a workspace
    /// is a view, so everything that is about one canvas asks the set rather than the graph.
    pub fn on_workspace(&self, id: WorkspaceId) -> impl Iterator<Item = (NodeId, &Node)> {
        self.nodes
            .iter()
            .filter(move |(_, n)| n.workspaces.contains(&id))
            .map(|(id, node)| (*id, node.as_ref()))
    }

    /// The Output whose picture stands for a workspace: the first by id that no node on it
    /// reads, since one that is read is a step on the way to another, or else the first.
    pub fn shown_output(&self, id: WorkspaceId) -> Option<NodeId> {
        let outputs = || self.on_workspace(id).filter(|(_, n)| n.def.is_output);
        outputs()
            .find(|(o, _)| !self.connections().iter().any(|c| c.from.node == *o))
            .or_else(|| outputs().next())
            .map(|(o, _)| o)
    }

    /// What a clip of this node plays: an Output is seen, and a Sound Out, a Tape or a Four-Track is heard.
    /// `None` for a node that no clip can be of.
    pub fn clip_of(&self, node: NodeId) -> Option<crate::timeline::Source> {
        use crate::nodes::sound::Role;
        use crate::timeline::Source;
        let def = self.get(node)?.def;
        if def.is_output {
            let is_patch = self.get(node)?.timeline().is_none();
            return is_patch.then_some(Source::Output(node));
        }
        let ends = matches!(def.sound, Some(Role::Ends(end)) if end.speaks);
        (ends || def.speaks.is_some()).then_some(Source::Heard(node))
    }

    /// The workspace a timeline's clip shows with this Output: of the canvases it is on, the one
    /// most of what it reads is on, or the first of those. `None` for anything else, a timeline's
    /// own included.
    pub fn patch_of(&self, output: NodeId) -> Option<WorkspaceId> {
        self.clip_of(output)?;
        let node = self.get(output)?;
        let on = |w: &&Workspace| w.kind.is_canvas() && node.workspaces.contains(&w.id);
        let read = self.walk([output], false);
        let here = |w: &&Workspace| {
            let nodes = read.iter().filter_map(|id| self.get(*id));
            nodes.filter(|n| n.workspaces.contains(&w.id)).count()
        };
        let canvases = self.workspaces.iter().filter(on);
        canvases
            .min_by_key(|w| std::cmp::Reverse(here(w)))
            .map(|w| w.id)
    }

    /// The workspaces the clips of the timeline on this one show: none for a canvas.
    pub fn played_by(&self, timeline: WorkspaceId) -> BTreeSet<WorkspaceId> {
        let outputs = self.timeline_on(timeline).map(|(_, t)| t.patches());
        let outputs = outputs.into_iter().flatten();
        outputs.filter_map(|output| self.patch_of(output)).collect()
    }

    /// The canvases a copy of the timeline on this workspace has copies of: each its clips show
    /// that reads its tags or its automation rows, and any such a cable goes over on the way.
    pub fn patches_reading(&self, timeline: WorkspaceId) -> BTreeSet<WorkspaceId> {
        let outputs = self.timeline_on(timeline).map(|(_, t)| t.patches());
        let outputs = outputs.unwrap_or_default();
        let on = self.on_workspace(timeline).map(|(id, _)| id);
        let fed = self.walk_over(on, true, |_| true);
        let shown = outputs.iter().filter(|o| fed.contains(o));
        let mut found: BTreeSet<_> = shown.filter_map(|o| self.patch_of(*o)).collect();
        let behind = self.walk_over(outputs.iter().copied(), false, |_| true);
        let between: BTreeSet<_> = fed.intersection(&behind).collect();
        for node in between.into_iter().filter_map(|id| self.get(*id)) {
            if node.workspaces.is_disjoint(&found) {
                found.extend(node.workspaces.first());
            }
        }
        found
    }

    /// Point the clips of the timeline a node holds, or the Timeline node it is, at the nodes `now` says
    /// theirs are.
    pub fn repatch(&mut self, node: NodeId, now: &HashMap<NodeId, NodeId>) {
        let node = self.get_mut(node).into_iter();
        for value in node.flat_map(|n| n.values.values_mut()) {
            match value {
                Value::Timeline(timeline) => {
                    Arc::make_mut(timeline).repatch(|id| now.get(&id).copied());
                }
                Value::Cue(of) | Value::Lane(of) => *of = now.get(of).copied().unwrap_or(*of),
                _ => {}
            }
        }
    }

    /// The timeline a Timeline node plays. None where it has none, or one that is gone.
    pub fn cued_by(&self, transport: NodeId) -> Option<(NodeId, &Arc<Timeline>)> {
        let id = self.get(transport)?.cue()?;
        Some((id, self.get(id)?.timeline()?))
    }

    /// The event row a Timeline node jumps in: the one picked, or the first of its timeline where none
    /// is or the one that was is gone.
    pub fn lane_of(&self, transport: NodeId) -> Option<(NodeId, &Hits)> {
        let node = self.get(transport)?;
        let rows = || self.hits_of(node.cue().unwrap_or(transport));
        let picked = rows().find(|(id, _)| Some(*id) == node.lane());
        picked.or_else(|| rows().next())
    }

    /// Every timeline a Timeline node plays, once for each that does.
    pub fn cued(&self) -> impl Iterator<Item = NodeId> {
        self.iter().filter_map(|(_, node)| node.cue())
    }

    /// The timeline a workspace is, and the node that holds it: none on a canvas.
    pub fn timeline_on(&self, id: WorkspaceId) -> Option<(NodeId, &Arc<Timeline>)> {
        self.workspace(id)
            .filter(|w| w.kind == WorkspaceKind::Timeline)?;
        self.on_workspace(id)
            .find_map(|(id, n)| Some((id, n.timeline()?)))
    }

    /// What is on a timeline's own workspace, itself among it, first made first.
    fn on_timeline(&self, timeline: NodeId) -> impl Iterator<Item = (NodeId, &Node)> {
        let on = self.get(timeline).and_then(|n| n.workspaces.first());
        on.into_iter().flat_map(|on| self.on_workspace(*on))
    }

    /// The rows of a timeline that are nodes, those of numbers, those that press and those of notes,
    /// first made first.
    pub fn node_rows(&self, timeline: NodeId) -> impl Iterator<Item = (NodeId, &Node)> {
        let nodes = self.on_timeline(timeline);
        nodes.filter(|(_, n)| n.row_name().is_some())
    }

    /// The automation rows of a timeline, by the nodes they are, first made first.
    pub fn automation_of(&self, timeline: NodeId) -> impl Iterator<Item = (NodeId, &Automation)> {
        let nodes = self.on_timeline(timeline);
        nodes.filter_map(|(id, n)| Some((id, n.automation()?)))
    }

    /// The event rows of a timeline, by the nodes they are, first made first.
    pub fn hits_of(&self, timeline: NodeId) -> impl Iterator<Item = (NodeId, &Hits)> {
        let nodes = self.on_timeline(timeline);
        nodes.filter_map(|(id, n)| Some((id, n.hits()?)))
    }

    /// The note rows of a timeline, by the nodes they are, first made first.
    pub fn notes_of(&self, timeline: NodeId) -> impl Iterator<Item = (NodeId, &Notes)> {
        let nodes = self.on_timeline(timeline);
        nodes.filter_map(|(id, n)| Some((id, n.notes()?)))
    }

    /// The tags of a timeline, by the nodes they are, first made first.
    pub fn tags_of(&self, timeline: NodeId) -> impl Iterator<Item = (NodeId, &Of)> {
        let nodes = self.on_timeline(timeline);
        nodes.filter_map(|(id, n)| Some((id, n.tag()?)))
    }

    /// The node that what goes into this row of a timeline comes to, where something does.
    pub fn input_of(&self, timeline: NodeId, row: RowId) -> Option<NodeId> {
        let mut nodes = self.on_timeline(timeline);
        nodes.find_map(|(id, n)| (n.records() == Some(row)).then_some(id))
    }

    /// The timeline a row that is a node, or a tag, is on.
    pub fn timeline_of(&self, row: NodeId) -> Option<(NodeId, &Arc<Timeline>)> {
        let is_on =
            |n: &&Node| n.row_name().is_some() || n.tag().is_some() || n.records().is_some();
        let on = self.get(row).filter(is_on)?;
        on.workspaces.iter().find_map(|on| self.timeline_on(*on))
    }

    /// The tags an Output is drawn from, over any cable and through other Outputs.
    pub fn tags_into(&self, output: NodeId) -> BTreeSet<NodeId> {
        let behind = self.walk_over([output], false, Flow::is_data).into_iter();
        let is_tag = |id: &NodeId| self.get(*id).is_some_and(|n| n.tag().is_some());
        behind.filter(is_tag).collect()
    }

    /// Where a link that shows this node goes: `active` where the node is on it, else the
    /// first workspace in project order that the node is on and `open` has a tab for, else
    /// the first it is on at all. `None` for a node that is not there.
    ///
    /// The one answer for every link to a node — a tag, an asset's user, the Status box, the
    /// MIDI window, a deck, an Output's `!` — so none of them opens a tab where one that is
    /// already open would do.
    pub fn home_of(
        &self,
        node: NodeId,
        active: Option<WorkspaceId>,
        open: &BTreeSet<WorkspaceId>,
    ) -> Option<WorkspaceId> {
        let on = &self.get(node)?.workspaces;
        let ordered = || {
            self.workspaces
                .iter()
                .map(|w| w.id)
                .filter(|w| on.contains(w))
        };
        active
            .filter(|w| on.contains(w))
            .or_else(|| ordered().find(|w| open.contains(w)))
            .or_else(|| ordered().next())
    }

    // ---------------------------------------------------------------- layout

    /// How one workspace is navigated. `Canvas` for an id that names no workspace.
    pub fn layout_of(&self, id: WorkspaceId) -> LayoutMode {
        self.workspace(id)
            .map_or(LayoutMode::default(), |w| w.layout)
    }

    /// Set one workspace's layout mode. False if the id names no workspace.
    pub fn set_layout(&mut self, id: WorkspaceId, layout: LayoutMode) -> bool {
        let Some(workspace) = self.workspace_mut(id) else {
            return false;
        };
        workspace.layout = layout;
        true
    }

    // ---------------------------------------------------------------- connections

    pub fn connections(&self) -> &[Connection] {
        &self.cables.list
    }

    /// Whether two graphs are the same document: the same workspaces, nodes and cables in the
    /// same order, and the same two counters. What an autosave is held against the save it
    /// followed.
    pub fn same_document(&self, other: &Graph) -> bool {
        self.next_id == other.next_id
            && self.next_workspace_id == other.next_workspace_id
            && self.workspaces == other.workspaces
            && self.nodes == other.nodes
            && self.cables.list == other.cables.list
    }

    /// Check a prospective connection without making it.
    pub fn can_connect(&self, from: PortRef, to: PortRef) -> Result<(), ConnectError> {
        self.check(from, to, None)
    }

    /// [`Graph::can_connect`], with the cycle question answered from a drag's [`Reach`]
    /// where it can be: what the canvas asks of every candidate port while a cable is in
    /// flight.
    pub fn can_connect_within(
        &self,
        reach: &Reach,
        from: PortRef,
        to: PortRef,
    ) -> Result<(), ConnectError> {
        self.check(from, to, Some(reach))
    }

    fn check(&self, from: PortRef, to: PortRef, reach: Option<&Reach>) -> Result<(), ConnectError> {
        let from_node = self
            .nodes
            .get(&from.node)
            .ok_or(ConnectError::NoSuchNode(from.node))?;

        let from_port = from_node
            .output(from.key)
            .ok_or(ConnectError::NoSuchPort(from))?;

        if from.node == to.node {
            return Err(ConnectError::SelfConnection(from.node));
        }
        self.can_hold(from_port.ty, to)?;
        // A node of math is a number until a sound is cabled into it, so it may go where only a sound
        // does, before or after.
        let may_sound = from_port.dual && from_node.def.sounds();
        if !may_sound {
            self.can_take(from_port.ty, to)?;
        }

        // Only an immediate data loop can deadlock the compiler. Action edges are CPU
        // events, and a loop through a delayed port is feedback: the consumer reads a
        // finished frame, so the compiler samples a texture instead of recursing.
        if Flow::of(from_port).is_immediate() && self.can_reach_within(reach, to.node, from.node) {
            return Err(ConnectError::WouldCycle {
                from: from.node,
                to: to.node,
            });
        }

        Ok(())
    }

    /// Whether an input takes a cable that carries this, wherever it comes from: all there is to ask
    /// of one from a node that is made with it (`nodes::tag`), which nothing goes into.
    pub fn can_take(&self, from: PortType, to: PortRef) -> Result<(), ConnectError> {
        self.can_hold(from, to)?;
        let port = self.get(to.node).and_then(|n| n.input(to.key));
        match port {
            Some(port) if !port.takes(from) => {
                Err(ConnectError::TypeMismatch { from, to: port.ty })
            }
            _ => Ok(()),
        }
    }

    /// Whether a cable that carries this may be on an input ([`PortDef::lands`]).
    fn can_hold(&self, from: PortType, to: PortRef) -> Result<(), ConnectError> {
        let node = self.get(to.node).ok_or(ConnectError::NoSuchNode(to.node))?;
        let port = node.input(to.key).ok_or(ConnectError::NoSuchPort(to))?;
        if crate::nodes::timing::is_inactive(node, to.key) {
            return Err(ConnectError::Inactive(to));
        }
        let to = port.ty;
        if from.is_data() != to.is_data() {
            return Err(ConnectError::ActionMismatch { from, to });
        }
        if !port.lands(from) {
            return Err(ConnectError::TypeMismatch { from, to });
        }
        Ok(())
    }

    /// Connect an output to an input. Replaces any existing connection into a data input.
    ///
    /// `Ok(false)` where that very cable is already there, which changes nothing: not the
    /// list, not its order and not a type.
    pub fn connect(&mut self, from: PortRef, to: PortRef) -> Result<bool, ConnectError> {
        self.can_connect(from, to)?;
        Ok(self.link(from, to))
    }

    /// The same connection with the pinning refusal left to
    /// [`Graph::settle_effective_types`]: what a **bulk** change uses, since whether one of
    /// its cables demotes a dual node would otherwise depend on the order a file lists them.
    ///
    /// It walks past a number of any rate onto a **dual** input, and onto any number input
    /// from a dual output inside a bulk change, whose type is not settled yet. Every other
    /// rule still applies.
    pub fn connect_loading(&mut self, from: PortRef, to: PortRef) -> Result<(), ConnectError> {
        match self.can_connect(from, to) {
            Ok(()) => {
                self.link(from, to);
                Ok(())
            }
            Err(ConnectError::TypeMismatch { from: a, to: b })
                if a.kind() == b.kind()
                    && matches!(a.kind(), Kind::Number | Kind::Color)
                    && (self.is_dual_input(to) || (self.bulk && self.is_dual_output(from))) =>
            {
                self.link(from, to);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// Is this an input whose `UniformNumber` is the graph's answer rather than its own
    /// declaration?
    fn is_dual_input(&self, to: PortRef) -> bool {
        self.nodes
            .get(&to.node)
            .and_then(|n| n.input(to.key))
            .is_some_and(|p| p.dual)
    }

    /// Is this an output whose type is the graph's answer rather than its own declaration?
    fn is_dual_output(&self, from: PortRef) -> bool {
        self.nodes
            .get(&from.node)
            .and_then(|n| n.output(from.key))
            .is_some_and(|p| p.dual)
    }

    /// Begin a **bulk** change: a file load, an import, a paste — many nodes and cables that
    /// arrive as one change rather than as a sequence of gestures.
    ///
    /// Until [`Graph::settle_effective_types`] ends it, an insert or a cable leaves the dual
    /// ports' effective types alone rather than working them out again across the graph,
    /// which made a load quadratic. `settle` works them out once, from the whole graph.
    pub fn begin_bulk(&mut self) {
        self.bulk = true;
    }

    /// Is a bulk change open? A caller inside one leaves the settling to whoever opened it.
    pub fn in_bulk(&self) -> bool {
        self.bulk
    }

    /// Seat a checked edge. `can_connect` has already passed. False where the edge is
    /// already there.
    fn link(&mut self, from: PortRef, to: PortRef) -> bool {
        // Action edges are many-to-many, but the same edge twice is still one edge; and a
        // data input fed by this very source already has the cable it is being given. What notes
        // bring is no cable of its own.
        if self.is_cable(from, to) {
            return false;
        }
        let is_data = self.nodes[&to.node]
            .input(to.key)
            .expect("checked by can_connect")
            .ty
            .is_data();
        if is_data {
            self.unlink_where(|c| c.to == to);
        }
        let flow = Flow::of(
            self.nodes[&from.node]
                .output(from.key)
                .expect("checked by can_connect"),
        );
        Arc::make_mut(&mut self.cables).push(Connection { from, to }, flow);
        self.invalidate();
        self.recompute_effective_types(&[to.node]);
        true
    }

    /// Remove every cable `doomed` picks, from the list and its index together. Returns the
    /// ones removed, and copies nothing where there are none — a graph an undo step shares
    /// stays shared.
    ///
    /// The derived views are the caller's to drop, since a caller removing nothing drops
    /// nothing.
    fn unlink_where(&mut self, doomed: impl Fn(&Connection) -> bool) -> Vec<Connection> {
        if !self.cables.list.iter().any(&doomed) {
            return Vec::new();
        }
        Arc::make_mut(&mut self.cables).remove_where(doomed)
    }

    /// Remove whatever feeds this input. Returns the connections that were removed.
    pub fn disconnect(&mut self, to: PortRef) -> Vec<Connection> {
        let removed = self.unlink_where(|c| c.to == to);
        if !removed.is_empty() {
            self.invalidate();
            self.recompute_effective_types(&[to.node]);
        }
        removed
    }

    /// Remove every cable into one of `id`'s inputs that its time mode puts away
    /// (`nodes::is_inactive`): what a change of mode drops in the same step, so a gear's
    /// Cycles left in a Speed never races off as a rate. Returns the ones removed.
    pub fn drop_inactive(&mut self, id: NodeId) -> Vec<Connection> {
        let Some(node) = self.nodes.get(&id) else {
            return Vec::new();
        };
        let inactive: Vec<&'static str> = node
            .inputs
            .iter()
            .map(|p| p.key)
            .filter(|key| crate::nodes::timing::is_inactive(node, key))
            .collect();
        let removed = self.unlink_where(|c| c.to.node == id && inactive.contains(&c.to.key));
        if !removed.is_empty() {
            self.invalidate();
            self.recompute_effective_types(&[id]);
        }
        removed
    }

    /// Remove every connection on one port, whichever side of it that port is bound as.
    /// Returns the ones removed. What a right-click on a port dot does: an input takes this
    /// over `disconnect` because the gesture reads the same on an output, which `disconnect`
    /// cannot touch at all.
    pub fn disconnect_port(&mut self, port: PortRef) -> Vec<Connection> {
        let removed = self.unlink_where(|c| c.from == port || c.to == port);
        if !removed.is_empty() {
            self.invalidate();
            let consumers: Vec<NodeId> = removed.iter().map(|c| c.to.node).collect();
            self.recompute_effective_types(&consumers);
        }
        removed
    }

    /// Remove every connection touching a node, in and out. Returns the ones removed.
    pub fn disconnect_node(&mut self, id: NodeId) -> Vec<Connection> {
        let removed = self.unlink_where(|c| c.from.node == id || c.to.node == id);
        if !removed.is_empty() {
            self.invalidate();
            let consumers: Vec<NodeId> = removed.iter().map(|c| c.to.node).collect();
            self.recompute_effective_types(&consumers);
        }
        removed
    }

    /// Remove one specific edge, which is what clicking a single cable does.
    pub fn disconnect_edge(&mut self, from: PortRef, to: PortRef) -> bool {
        let removed = !self
            .unlink_where(|c| c.from == from && c.to == to)
            .is_empty();
        if removed {
            self.invalidate();
            self.recompute_effective_types(&[to.node]);
        }
        removed
    }

    /// What feeds this data input, if anything: what is cabled into it, or else what the notes cabled
    /// into its node bring it.
    ///
    /// Out of the index: the cables into this one node, which is a handful, rather than every
    /// cable in the graph. The same for those below.
    pub fn source_of(&self, to: PortRef) -> Option<PortRef> {
        self.cabled_into(to).or_else(|| self.noted(to))
    }

    /// The far end of the cable that lands on this input itself.
    pub fn cabled_into(&self, to: PortRef) -> Option<PortRef> {
        let cables = self.cables.entering(to.node).iter();
        cables.filter(|c| c.to.key == to.key).map(|c| c.from).next()
    }

    fn is_cable(&self, from: PortRef, to: PortRef) -> bool {
        let mut cables = self.cables.entering(to.node).iter();
        cables.any(|c| c.from == from && c.to == to)
    }

    /// The output that a cable of notes into a node stands for at one of its inputs
    /// ([`PortType::Notes`]). One that [plays its own](Node::plays_itself) has them of itself where
    /// there is no such cable.
    fn noted(&self, to: PortRef) -> Option<PortRef> {
        if !NOTES.contains(&to.key) {
            return None;
        }
        let cables = self.cables.entering(to.node).iter();
        let mut from = cables.map(|c| c.from).filter(|from| {
            let output = self.get(from.node).and_then(|n| n.output(from.key));
            output.is_some_and(|port| port.ty.is_notes())
        });
        let own = || self.get(to.node)?.plays_itself().then_some(to.node);
        let from = from.next().map(|from| from.node).or_else(own)?;
        Some(PortRef::new(from, to.key))
    }

    /// What an output carries, and what each of the three does that a cable of notes stands for, which
    /// have no port of their own.
    pub fn carries(&self, from: PortRef) -> Option<PortType> {
        let node = self.get(from.node)?;
        if let Some(port) = node.output(from.key) {
            return Some(port.ty);
        }
        let plays = node.outputs.iter().any(|port| port.ty.is_notes());
        let is_noted = plays && NOTES.contains(&from.key);
        is_noted.then_some(if from.key == GATE {
            PortType::ListAction
        } else {
            PortType::ListNumber
        })
    }

    /// Everything feeding this input. A data input has at most one; an action input may
    /// have many, because action connections are many-to-many, and the notes that come to its node
    /// press it beside those, each once where it has a cable there too.
    pub fn sources_of(&self, to: PortRef) -> impl Iterator<Item = PortRef> + '_ {
        self.cables
            .entering(to.node)
            .iter()
            .filter(move |c| c.to.key == to.key)
            .map(|c| c.from)
            .chain(
                self.noted(to)
                    .filter(move |from| self.is_unfed_or_event(to) && !self.is_cable(*from, to)),
            )
    }

    /// Whether what notes bring an input reaches it: a cable of its own is instead of them, but for a
    /// button, which hears every one there is.
    fn is_unfed_or_event(&self, to: PortRef) -> bool {
        let input = self.get(to.node).and_then(|node| node.input(to.key));
        input.is_some_and(|port| port.ty.is_event()) || self.cabled_into(to).is_none()
    }

    /// Every cable into one node, whatever input it lands on, out of the index.
    pub fn cables_into(&self, node: NodeId) -> &[Cable] {
        self.cables.entering(node)
    }

    /// Every input this output feeds. For action outputs there may be many.
    pub fn targets_of(&self, from: PortRef) -> impl Iterator<Item = PortRef> + '_ {
        self.cables
            .leaving(from.node)
            .iter()
            .filter(move |c| c.from.key == from.key)
            .map(|c| c.to)
    }

    // ---------------------------------------------------------------- dual ports

    /// What arrives at one of `id`'s inputs, as a rate: the effective rate of the output
    /// cabled into it, or the uniform an unconnected number or color control compiles to.
    /// Anything else — an input bound to a prelude global, an action button — is a field,
    /// because that is what the node has to read.
    fn brings(&self, id: NodeId, node: &Node, key: &'static str) -> Rate {
        match self.source_of(PortRef::new(id, key)) {
            Some(src) => self
                .nodes
                .get(&src.node)
                .and_then(|n| n.output(src.key))
                .and_then(|o| o.ty.rate())
                .unwrap_or(Rate::Varying),
            None => match node.controls.get(key) {
                Some(ControlValue::Float(_) | ControlValue::Color(_)) => Rate::Uniform,
                _ => Rate::Varying,
            },
        }
    }

    /// What rate a node's dual outputs run at on this instance: the highest any of its dual
    /// inputs brings, ordered uniform < list < sound < varying.
    ///
    /// `Uniform` while every one resolves to a uniform. A list and a sound together are a sound of as
    /// many voices. A field beside either is refused at the cable, and a file that holds both
    /// settles as a field, which drops the other. A node whose formula asks where the pixel is, is `Varying` whatever comes in.
    fn effective_rate(&self, id: NodeId) -> Rate {
        let Some(node) = self.nodes.get(&id) else {
            return Rate::Varying;
        };
        if node.reads_point() {
            return Rate::Varying;
        }
        let mut rate = Rate::Uniform;
        for p in node.inputs.iter().filter(|p| p.dual) {
            match self.brings(id, node, p.key) {
                Rate::Varying => return Rate::Varying,
                Rate::Sound if node.def.sounds() => rate = Rate::Sound,
                Rate::List if rate == Rate::Uniform => rate = Rate::List,
                Rate::List | Rate::Sound | Rate::Uniform => {}
            }
        }
        rate
    }

    /// Write one node's dual outputs' effective type into its instance ports.
    fn retype(&mut self, id: NodeId) {
        if !self.nodes.get(&id).is_some_and(|n| Self::is_dual(n)) {
            return;
        }
        let rate = self.effective_rate(id);
        self.write_rate(id, rate);
    }

    /// Write `rate` into one node's dual outputs, where it is not there already. An output
    /// declared as one value a frame is never a field: what brought one is a cable about to be
    /// dropped, and until it is the output is one value.
    fn write_rate(&mut self, id: NodeId, rate: Rate) {
        let Some(node) = self.nodes.get_mut(&id) else {
            return;
        };
        let def = node.def;
        let answer = |p: &PortDef| {
            let field = def.output(p.key).is_some_and(|o| o.ty.is_varying());
            match rate {
                Rate::Varying if !field => p.ty.with_rate(Rate::Uniform),
                rate => p.ty.with_rate(rate),
            }
        };
        let stands = node
            .outputs
            .iter()
            .filter(|p| p.dual)
            .all(|p| p.ty == answer(p));
        // Only a node whose answer changes is written, so every other one stays shared with
        // the graph before the edit.
        if !stands {
            for p in Arc::make_mut(node).outputs.iter_mut().filter(|p| p.dual) {
                p.ty = answer(p);
            }
        }
    }

    /// Work out the rate of every dual output of the nodes `among` passes, producers first.
    ///
    /// One pass over the immediate edges settles everything but what a **loop through a Last
    /// Frame** carries, since its output is both delayed and dual: whether it is a list can
    /// depend on a node that comes after it. So those start at one number and the pass runs
    /// again until none of them moves. A rate only ever goes up from there, so it ends, and it
    /// ends at the least that is true: a list cabled out of a loop leaves no list going round
    /// it with nowhere to come from.
    fn work_out_rates(&mut self, among: impl Fn(NodeId) -> bool) {
        let order: Vec<NodeId> = self
            .immediate_order()
            .into_iter()
            .filter(|id| among(*id))
            .collect();
        let carried: Vec<PortRef> = order
            .iter()
            .filter_map(|id| Some((id, self.nodes.get(id)?)))
            .flat_map(|(id, n)| {
                n.outputs
                    .iter()
                    .filter(|p| p.dual && p.delayed)
                    .map(|p| PortRef::new(*id, p.key))
            })
            .collect();
        for port in &carried {
            self.write_rate(port.node, Rate::Uniform);
        }
        loop {
            let before = self.types_of(&carried);
            for id in &order {
                self.retype(*id);
            }
            if self.types_of(&carried) == before {
                return;
            }
        }
    }

    fn types_of(&self, ports: &[PortRef]) -> Vec<Option<PortType>> {
        ports
            .iter()
            .map(|p| Some(self.nodes.get(&p.node)?.output(p.key)?.ty))
            .collect()
    }

    /// `seeds` and every node whose rates can follow from theirs: downstream over immediate
    /// edges, and over a Last Frame's, which carries its rate with it.
    fn retyped_with(&self, seeds: &[NodeId]) -> HashSet<NodeId> {
        let mut seen: HashSet<NodeId> = seeds.iter().copied().collect();
        let mut queue: VecDeque<NodeId> = seeds.iter().copied().collect();
        while let Some(n) = queue.pop_front() {
            let node = self.nodes.get(&n);
            for c in self.cables.leaving(n) {
                let carries = c.flow.is_immediate()
                    || node
                        .and_then(|n| n.output(c.from.key))
                        .is_some_and(|p| p.dual);
                if carries && seen.insert(c.to.node) {
                    queue.push_back(c.to.node);
                }
            }
        }
        seen
    }

    /// Write every dual node's dual inputs' effective type, and whether each takes a list,
    /// into its instance ports.
    ///
    /// A dual node is **pinned against a field** when flipping it to one would leave one of
    /// its outputs feeding an input that reads a uniform number or a list, or a node fed a
    /// list elsewhere; and **against a list** when a flip to a list would leave one feeding an
    /// input that is not a list, or a node fed a field elsewhere; and **against a sound** the
    /// same way, and where it is a node that has nothing to do at every sample. Its inputs then
    /// read `UniformNumber`, or refuse a list or a sound, which is the type a cable may bring
    /// them.
    ///
    /// Computed the way it propagates, which is **upstream**: one pass over the connections
    /// finds the dual nodes a reader pins outright, and a walk back through the dual producers
    /// feeding those carries the answer to every node that would flip with them. Asking each
    /// dual node the question separately is the same answer at the cost of a downstream walk
    /// per node, and each of those rescans the edge list.
    ///
    /// Nothing here reads a pin, only the static `PortDef::dual` and the output modes settled
    /// before it, so the answer does not depend on what the last sweep wrote.
    ///
    /// Pinning never orphans a cable: a node pinned against a field has no field feeding it,
    /// or the flip that brought one would already have made the cable it is pinned by
    /// illegal, and the same for a list.
    fn repin(&mut self) {
        // Seeded with the nodes a reader pins outright, beside the reverse edges a pin
        // travels back along: a consumer that would flip, to the producers flipping it.
        let mut no_field: HashSet<NodeId> = HashSet::new();
        let mut no_list: HashSet<NodeId> = HashSet::new();
        let mut no_sound: HashSet<NodeId> = HashSet::new();
        let mut producers: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for c in &self.cables.list {
            let Some(flips) = self
                .nodes
                .get(&c.from.node)
                .and_then(|n| n.output(c.from.key))
                .filter(|p| p.dual)
                .map(|p| p.ty)
            else {
                continue;
            };
            let Some(consumer) = self.nodes.get(&c.to.node) else {
                continue;
            };
            let Some(input) = consumer.input(c.to.key) else {
                continue;
            };
            if !input.dual {
                if !flips.with_rate(Rate::Varying).feeds(input.ty) {
                    no_field.insert(c.from.node);
                }
                if !input.lands(flips.with_rate(Rate::List)) {
                    no_list.insert(c.from.node);
                }
                if !flips.with_rate(Rate::Sound).feeds(input.ty) {
                    no_sound.insert(c.from.node);
                }
                continue;
            }
            producers.entry(c.to.node).or_default().push(c.from.node);
            // An input whose node is never a field: Get's Index.
            if !declared(consumer, input).is_varying() {
                no_field.insert(c.from.node);
            }
            if consumer.reads_point() {
                no_list.insert(c.from.node);
            }
            if consumer.reads_point() || !consumer.def.sounds() {
                no_sound.insert(c.from.node);
            }
            // A consumer fed the other rate elsewhere would be both.
            for other in consumer
                .inputs
                .iter()
                .filter(|p| p.dual && p.key != c.to.key)
            {
                let port = PortRef::new(c.to.node, other.key);
                if self.source_of(port).is_some_and(|s| s.node == c.from.node) {
                    continue;
                }
                match self.brings(c.to.node, consumer, other.key) {
                    Rate::Varying => {
                        no_list.insert(c.from.node);
                        no_sound.insert(c.from.node);
                    }
                    Rate::List | Rate::Sound => {
                        no_field.insert(c.from.node);
                    }
                    Rate::Uniform => {}
                }
            }
        }
        for pinned in [&mut no_field, &mut no_list, &mut no_sound] {
            let mut queue: VecDeque<NodeId> = pinned.iter().copied().collect();
            while let Some(n) = queue.pop_front() {
                for producer in producers.get(&n).into_iter().flatten() {
                    if pinned.insert(*producer) {
                        queue.push_back(*producer);
                    }
                }
            }
        }
        let duals: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, n)| Self::is_dual(n))
            .map(|(id, _)| *id)
            .collect();
        for id in duals {
            let node = &self.nodes[&id];
            let mode = self.effective_rate(id);
            let brought: Vec<(&'static str, Rate)> = node
                .inputs
                .iter()
                .filter(|p| p.dual)
                .map(|p| (p.key, self.brings(id, node, p.key)))
                .collect();
            let answer = |p: &PortDef| {
                let declared = declared(node, p);
                let ty = match mode {
                    Rate::List => declared.with_rate(Rate::List),
                    Rate::Sound => declared.with_rate(Rate::Sound),
                    Rate::Varying => declared,
                    Rate::Uniform if declared.is_varying() && !no_field.contains(&id) => declared,
                    Rate::Uniform => declared.with_rate(Rate::Uniform),
                };
                let has_field = {
                    node.reads_point()
                        || brought
                            .iter()
                            .any(|(key, rate)| *key != p.key && *rate == Rate::Varying)
                };
                (
                    ty,
                    !no_list.contains(&id) && !has_field,
                    node.def.sounds() && !no_sound.contains(&id) && !has_field,
                )
            };
            let answers: Vec<(PortType, bool, bool)> = node
                .inputs
                .iter()
                .map(|p| {
                    if p.dual {
                        answer(p)
                    } else {
                        (p.ty, p.takes_list, p.takes_sound)
                    }
                })
                .collect();
            let stands = node
                .inputs
                .iter()
                .zip(&answers)
                .all(|(p, a)| (p.ty, p.takes_list, p.takes_sound) == *a);
            // Only a node whose answer changes is written, as in `retype`.
            if stands {
                continue;
            }
            let node = Arc::make_mut(self.nodes.get_mut(&id).expect("listed above"));
            for (p, (ty, takes_list, takes_sound)) in node.inputs.iter_mut().zip(answers) {
                p.ty = ty;
                p.takes_list = takes_list;
                p.takes_sound = takes_sound;
            }
        }
    }

    /// Recompute every dual output at or below `seeds`, then every dual node's input pins.
    ///
    /// A dual output is only ever fed downstream, so the closure over immediate edges and a
    /// Last Frame's is exactly the set a change can reach ([`Graph::retyped_with`]), and
    /// [`Graph::work_out_rates`] settles it. The pins are a sweep of their own, because they
    /// run the other way; see [`Graph::repin`].
    ///
    /// **Nothing derived is invalidated.** A flip between two rates leaves a cable's `Flow`
    /// alone — both are data, and whether a port is delayed is its definition's — so the index
    /// and the orders still describe the graph.
    ///
    /// Inside a bulk change this does nothing: the change ends in
    /// [`Graph::settle_effective_types`], which works every type out at once.
    pub fn recompute_effective_types(&mut self, seeds: &[NodeId]) {
        if self.bulk || !self.has_duals() {
            return;
        }
        if !seeds.is_empty() {
            let affected = self.retyped_with(seeds);
            self.work_out_rates(|id| affected.contains(&id));
        }
        self.repin();
    }

    /// Recompute every dual port in the graph, then drop the cables that leaves illegal.
    ///
    /// What a **bulk** change ends with — a file load, an import, a paste, the project file's
    /// glue — and what closes the one [`Graph::begin_bulk`] opened. The types are a function
    /// of the whole graph rather than of the order its cables arrived in, so they are
    /// resolved once at the end, and a consumer left reading a field as a uniform number
    /// loses its cable here rather than staying in the graph as an edge the editor could not
    /// have made. Returns the connections dropped, for the caller to report.
    pub fn settle_effective_types(&mut self) -> Vec<Connection> {
        self.bulk = false;
        let mut dropped = Vec::new();
        if !self.has_duals() {
            return dropped;
        }
        // One pass is almost always the whole of it: every cable dropped carries a field
        // into an input that reads a uniform number, and a node in `UniformNumber` mode has
        // no field feeding it, so a drop rarely changes an answer. A bulk change may have
        // seated a dual output's cable before its type was known, though, and dropping one
        // of those can hand its consumer back its knob — so the sweep runs again until
        // nothing drops. Each pass drops a cable, so it ends.
        loop {
            self.work_out_rates(|_| true);
            self.repin();
            let illegal: Vec<Connection> = self
                .cables
                .list
                .iter()
                .filter(|c| {
                    let source = self
                        .nodes
                        .get(&c.from.node)
                        .and_then(|n| n.output(c.from.key));
                    let target = self.nodes.get(&c.to.node).and_then(|n| n.input(c.to.key));
                    matches!((source, target), (Some(from), Some(to)) if !to.lands(from.ty))
                })
                .copied()
                .collect();
            if illegal.is_empty() {
                return dropped;
            }
            let removed = self.unlink_where(|c| illegal.contains(c));
            self.invalidate();
            dropped.extend(removed);
        }
    }

    // ---------------------------------------------------------------- formulas

    /// Why `id` cannot be a field where it stands, in a formula's own words, or `None` where
    /// it can: a list comes in, or what it feeds reads one number a frame ([`Graph::repin`]).
    /// A node with no dual output is never refused.
    fn refuses_point(&self, id: NodeId) -> Option<&'static str> {
        let node = self.nodes.get(&id).filter(|n| Self::is_dual(n))?;
        if node
            .inputs
            .iter()
            .any(|p| p.dual && self.brings(id, node, p.key) == Rate::List)
        {
            return Some("A list is cabled in, and x and y are one place: use item, or unplug it");
        }
        node.inputs
            .iter()
            .any(|p| p.dual && !p.ty.is_varying())
            .then_some("What this feeds takes one number a frame, so there is no x or y here")
    }

    /// Write the formula `id` holds under `key`, and say whether the code that runs is another
    /// from before. `None` where the node has no such value.
    ///
    /// A formula with a mistake in it is held beside the last that worked, which goes on
    /// running, and so is one that would make a field of a node whose cables do not allow it:
    /// [`Graph::settle_formulas`] takes that one up when they do.
    pub fn write_formula(&mut self, id: NodeId, key: &'static str, text: &str) -> Option<bool> {
        let node = self.nodes.get(&id)?;
        let dialect = node.def.value(key)?.dialect()?;
        let mut formula = node
            .values
            .get(key)
            .and_then(Value::formula)
            .cloned()
            .unwrap_or_else(|| Formula::new("", dialect));
        let was = formula.program().code();
        formula.write(text.to_string(), dialect, self.refuses_point(id));
        let changed = formula.program().code() != was;
        self.get_mut(id)?
            .values
            .insert(key, Value::Formula(formula));
        if changed {
            self.recompute_effective_types(&[id]);
        }
        Some(changed)
    }

    /// Take up every formula that was waiting for its cables and no longer has to, and name
    /// the nodes whose code that changed. What a change to the graph's shape ends with.
    pub fn settle_formulas(&mut self) -> Vec<NodeId> {
        let waiting: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.formula().is_some_and(Formula::waits))
            .map(|(id, _)| *id)
            .collect();
        let mut changed = Vec::new();
        for id in waiting {
            let refused = self.refuses_point(id);
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            let Some((key, mut formula)) = node
                .values
                .iter()
                .find_map(|(key, v)| Some((*key, v.formula()?.clone())))
            else {
                continue;
            };
            let was = formula.clone();
            formula.retry(refused);
            if formula == was {
                continue;
            }
            let runs = formula.program().code() != was.program().code();
            if let Some(node) = self.get_mut(id) {
                node.values.insert(key, Value::Formula(formula));
            }
            if runs {
                self.recompute_effective_types(&[id]);
                changed.push(id);
            }
        }
        changed
    }

    /// Does any node here have a dual output? A graph with no uniform-number maths pays
    /// nothing.
    fn has_duals(&self) -> bool {
        self.nodes.values().any(|n| Self::is_dual(n))
    }

    /// A node whose port types are not its own: the one that carries a dual output, and
    /// therefore the dual inputs feeding it.
    fn is_dual(node: &Node) -> bool {
        node.outputs.iter().any(|p| p.dual)
    }

    // ---------------------------------------------------------------- traversal

    /// Every node reachable from `seeds` over immediate data edges, the seeds excluded
    /// unless one reaches another. `downstream` picks the direction: producers to
    /// consumers, or the reverse.
    ///
    /// Immediate, so the answer is also where the compiler would descend: the walk it makes
    /// from an Output's input stops at a delayed port.
    fn walk(&self, seeds: impl IntoIterator<Item = NodeId>, downstream: bool) -> HashSet<NodeId> {
        self.walk_over(seeds, downstream, Flow::is_immediate)
    }

    /// [`Graph::walk`] over the edges `over` says yes to.
    fn walk_over(
        &self,
        seeds: impl IntoIterator<Item = NodeId>,
        downstream: bool,
        over: fn(Flow) -> bool,
    ) -> HashSet<NodeId> {
        let mut seen = HashSet::new();
        let mut queue: VecDeque<NodeId> = seeds.into_iter().collect();
        while let Some(n) = queue.pop_front() {
            let (cables, far): (&[Cable], fn(&Cable) -> NodeId) = if downstream {
                (self.cables.leaving(n), |c| c.to.node)
            } else {
                (self.cables.entering(n), |c| c.from.node)
            };
            for c in cables.iter().filter(|c| over(c.flow)) {
                if seen.insert(far(c)) {
                    queue.push_back(far(c));
                }
            }
        }
        seen
    }

    /// Every node that what this one says comes to, over any cable: an event it fires as well as a
    /// number.
    pub fn moves(&self, node: NodeId) -> HashSet<NodeId> {
        self.walk_over([node], true, |_| true)
    }

    /// Can `start` reach `goal` by following immediate data edges downstream? A node reaches
    /// itself. The cycle check asks it of a prospective cable. One walk per call: a caller
    /// asking about one node many times keeps the set, as a cable drag keeps a [`Reach`].
    pub fn can_reach(&self, start: NodeId, goal: NodeId) -> bool {
        start == goal || self.walk([goal], false).contains(&start)
    }

    /// [`Graph::can_reach`], answered from a drag's [`Reach`] where it covers the question.
    pub fn can_reach_within(&self, reach: Option<&Reach>, start: NodeId, goal: NodeId) -> bool {
        reach
            .filter(|r| Arc::ptr_eq(&r.cables, &self.cables))
            .and_then(|r| r.answers(start, goal))
            .unwrap_or_else(|| self.can_reach(start, goal))
    }

    /// Walk where one end of a cable drag reaches: upstream of an output, downstream of an
    /// input. Once per drag; see [`Reach`].
    pub fn reach(&self, end: PortRef) -> Reach {
        let upstream = self
            .nodes
            .get(&end.node)
            .is_some_and(|n| n.output(end.key).is_some());
        Reach {
            end,
            upstream,
            nodes: self.walk([end.node], !upstream),
            cables: Arc::clone(&self.cables),
        }
    }

    /// Which Output nodes are downstream of this node, following data edges.
    ///
    /// This is what decides whose shader has to be rebuilt when a connection changes. An
    /// Output that is itself downstream of another Output is included: §2b's `frame` port
    /// makes that a real edge.
    pub fn downstream_outputs(&self, start: NodeId) -> Vec<NodeId> {
        let mut seen = HashSet::from([start]);
        let mut queue = VecDeque::from([start]);
        let mut outputs = Vec::new();

        if self.nodes.get(&start).is_some_and(|n| n.def.is_output) {
            outputs.push(start);
        }
        while let Some(n) = queue.pop_front() {
            for c in self.cables.leaving(n).iter().filter(|c| c.flow.is_data()) {
                let next = c.to.node;
                if seen.insert(next) {
                    if self.nodes.get(&next).is_some_and(|n| n.def.is_output) {
                        outputs.push(next);
                    }
                    queue.push_back(next);
                }
            }
        }
        outputs
    }

    /// An estimate of the heap this graph occupies, in bytes.
    ///
    /// A `Graph`'s real size is not measurable without an allocator hook: this sums a
    /// per-node constant with the entries that actually vary between graphs. Calibrated so
    /// that a 200-node graph reads near 150 KB, which is what one measures.
    pub fn footprint(&self) -> usize {
        let nodes: usize = self.nodes.values().map(|n| footprint::node(n)).sum();
        self.nodes.len() * footprint::ENTRY
            + nodes
            + self.cables.list.len() * footprint::CONNECTION
            + self.workspaces.len() * footprint::WORKSPACE
    }

    /// What this graph holds that `other` does not, in the bytes [`Self::footprint`] counts.
    ///
    /// The undo ring is capped by this. Two graphs an edit apart share every node it did not
    /// write, and share the cable list and the workspace list unless it wrote those, so a
    /// step costs its own map of node pointers and whatever it holds alone — a scrub of one
    /// knob is one node, not the whole graph.
    pub fn footprint_beside(&self, other: &Self) -> usize {
        let nodes: usize = self
            .nodes
            .iter()
            .filter(|(id, n)| other.nodes.get(id).is_none_or(|o| !Arc::ptr_eq(n, o)))
            .map(|(id, n)| footprint::node_beside(n, other.nodes.get(id).map(|o| &**o)))
            .sum();
        let connections = if Arc::ptr_eq(&self.cables, &other.cables) {
            0
        } else {
            self.cables.list.len() * footprint::CONNECTION
        };
        let workspaces = if Arc::ptr_eq(&self.workspaces, &other.workspaces) {
            0
        } else {
            self.workspaces.len() * footprint::WORKSPACE
        };
        self.nodes.len() * footprint::ENTRY + nodes + connections + workspaces
    }

    /// Drop both orders. Any change to the node set or the connections calls this; control
    /// values and positions do not, because nothing derived depends on them.
    pub(crate) fn invalidate(&mut self) {
        self.topo.take();
        self.tick_topo.take();
    }
}

/// The type a node's definition gives one of its inputs, which a dual input's effective type
/// is worked out from. The instance's own where the definition has no such input.
fn declared(node: &Node, port: &PortDef) -> PortType {
    node.def.input(port.key).map_or(port.ty, |p| p.ty)
}

/// The constants [`Graph::footprint`] sums.
mod footprint {
    use super::Node;

    /// One entry in the graph's map: an id and a pointer, in a B-tree node with room for
    /// more.
    pub const ENTRY: usize = 24;
    /// A `Node` with its port lists, its maps and their table allocations.
    const NODE: usize = 320;
    /// One `PortDef` in a node's copy of its definition's port lists.
    const PORT: usize = 32;
    /// One entry in `controls`, in a table sized for more.
    const CONTROL: usize = 48;
    /// One entry in `options`: a key and a heap-allocated value.
    const OPTION: usize = 96;
    /// One entry in `values`: a range is `Copy` and small, a note's prose is not, so this is
    /// the floor rather than the figure. A graph whose notes are essays pays more than the
    /// estimate says, and the byte budget is a budget, not an accountant.
    const VALUE: usize = 48;
    /// One clip on a timeline, with the name of its file.
    const CLIP: usize = 208;
    /// One workspace id in a node's set, as a `BTreeSet` node holds it.
    const MEMBERSHIP: usize = 32;
    /// One cable, with its two index entries and its share of the two orders.
    pub const CONNECTION: usize = 96;
    pub const WORKSPACE: usize = 96;

    pub fn node(n: &Node) -> usize {
        node_beside(n, None)
    }

    /// One node, counting a painting's pixels unless `other` — the same node on the far side
    /// of an edit — holds that very picture. A painting is the one value that can be
    /// megabytes, and a step that turned a brush knob shares its picture with the graph
    /// beside it, so counting it there would spend the budget on bytes nobody copied.
    pub fn node_beside(n: &Node, other: Option<&Node>) -> usize {
        let pictures: usize = n
            .values
            .iter()
            .filter_map(|(key, v)| Some((key, v.painting()?)))
            .filter(|(key, p)| {
                other
                    .and_then(|o| o.values.get(*key))
                    .and_then(super::Value::painting)
                    .is_none_or(|q| !q.shares(p))
            })
            .map(|(_, p)| p.bytes())
            .sum();
        // A timeline is shared the same way, and holds a clip for every cut in it.
        let clips = n
            .timeline()
            .filter(|t| {
                other
                    .and_then(Node::timeline)
                    .is_none_or(|o| !std::sync::Arc::ptr_eq(o, t))
            })
            .map_or(0, |t| t.clips().count() * CLIP);
        NODE + (n.inputs.len() + n.outputs.len()) * PORT
            + n.controls.len() * CONTROL
            + n.options.len() * OPTION
            + n.values.len() * VALUE
            + n.workspaces.len() * MEMBERSHIP
            + pictures
            + clips
    }
}

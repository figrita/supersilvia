// SPDX-License-Identifier: AGPL-3.0-or-later

//! Applying a command, and what it leaves for the rest of the app to do.
//!
//! `apply` is the one door into the graph: every change to it arrives as a `Command`, is
//! checked here, and comes back as an [`Applied`] naming whatever must be rebuilt before the
//! next frame.

use super::Document;
use super::history::{Origin, Step};
use crate::app::files::{Brought, bring_media};
use crate::command::{Clip, ClipEdge, Command, CommandError, Seed};
use crate::graph::{ControlValue, Graph, NodeId, PortRef, Value, WorkspaceId};
use crate::nodes::library::Starter;
use crate::nodes::sound::soundout;
use crate::nodes::{Control, ValueKind, actionrow, automationrow, noterow};
use crate::project::Project;
use crate::timeline::automation::Automation;
use crate::timeline::curve::{Curve, Ease, Key};
use crate::timeline::edit::{Change, covering};
use crate::timeline::hits::Hits;
use crate::timeline::tag::Of;
use crate::timeline::{ClipId, Fps, Frames, Source};
use crate::ui::layout::{HORIZONTAL_MARGIN, VERTICAL_MARGIN};
use emath::Pos2;
use std::collections::HashMap;

/// What an edit reads that is not the document's.
pub(in crate::app) struct Env<'a> {
    /// The project an imported workspace copies its media into.
    pub project: &'a Project,
    /// The width and height a new Output is made at, the preference's; `None` is the Output's
    /// own default.
    pub output_resolution: Option<(u32, u32)>,
}

/// Have a node play this timeline, where it is a Timeline node.
fn cue(graph: &mut Graph, node: NodeId, timeline: NodeId) {
    let Some(node) = graph.get_mut(node) else {
        return;
    };
    let holds = node.def.values.iter().find(|v| v.kind == ValueKind::Cue);
    if let Some(value) = holds {
        node.values.insert(value.key, Value::Cue(timeline));
    }
}

/// Insert a node of the named kind as [`crate::nodes::add_to_graph_on`] does, and give a new
/// Output the size `env` asks for: every option of an Output drawn by the resolution picker,
/// where the size is one a file would open with. A new Timeline node plays the first timeline there is.
pub(super) fn add_node(
    graph: &mut Graph,
    slug: &str,
    at: Pos2,
    workspace: WorkspaceId,
    env: &Env<'_>,
) -> Option<NodeId> {
    let id = crate::nodes::add_to_graph_on(graph, slug, at, workspace)?;
    let timelines = crate::nodes::timelineplayer::timelines(graph);
    if let Some(first) = timelines.first().map(|(timeline, ..)| *timeline) {
        cue(graph, id, first);
    }
    if let Some((w, h)) = env.output_resolution
        && let Some(node) = graph.get_mut(id)
        && node.def.is_output
    {
        let size = format!("{w}x{h}");
        if crate::nodes::output::holds_resolution(&size) {
            for option in node.def.options.iter().filter(|o| o.resolution) {
                node.options.insert(option.key, size.clone());
            }
        }
    }
    Some(id)
}

/// Take the cable between `ends` out and carry it through `node` instead, in by the first of
/// `ports` and out by the second. On a caller's copy, so a refusal changes nothing.
pub(super) fn splice(
    graph: &mut Graph,
    node: NodeId,
    (from, to): (PortRef, PortRef),
    (input, output): (&'static str, &'static str),
) -> Result<(), CommandError> {
    if !graph.disconnect_edge(from, to) {
        return Err(CommandError::NotConnected(to));
    }
    graph
        .connect(from, PortRef::new(node, input))
        .and_then(|_| graph.connect(PortRef::new(node, output), to))
        .map(drop)
        .map_err(CommandError::Refused)
}

/// What a command did that some other part answers for.
#[derive(Debug)]
pub(in crate::app) struct Applied {
    /// The command as it was applied: fitted to its definition by `coerce`.
    pub command: Command,
    /// Outputs whose shader the edit changed.
    pub stale: Vec<NodeId>,
    /// Nodes the edit took out of the graph. Whatever was built for them, and the
    /// selection of them, goes too.
    pub removed: Vec<NodeId>,
    /// Nodes a paste or a duplicate made, which become the selection: the next drag moves
    /// what was just made.
    pub planted: Vec<NodeId>,
    /// A workspace the edit removed, whose tab closes with it.
    pub closed: Option<WorkspaceId>,
    pub imported: Option<Arrived>,
    /// What a paste brought into `assets/` from another project, or could not find. `None`
    /// where it touched no file.
    pub brought: Option<Brought>,
    /// True where the command named nothing to act on — an empty selection — and so
    /// changed nothing, opened no step and has nothing to publish.
    pub nothing: bool,
}

/// What an import brought in.
#[derive(Debug)]
pub struct Arrived {
    /// The workspace to show. The patches a timeline brought are in the project beside it.
    pub workspace: WorkspaceId,
    pub said: String,
    /// Its media that is still to be copied.
    pub coming: Vec<crate::project::copying::Coming>,
}

impl Applied {
    fn new(command: Command) -> Self {
        Self {
            command,
            stale: Vec::new(),
            removed: Vec::new(),
            planted: Vec::new(),
            closed: None,
            imported: None,
            brought: None,
            nothing: false,
        }
    }
}

impl Document {
    /// Apply one command. The only way anything in the graph changes.
    ///
    /// A refused command leaves the graph, the history and the serial exactly as it found
    /// them. One that succeeds has opened an undo step or joined the gesture in progress —
    /// which `origin` decides, see `history` — unless it only folds a section, and what it means for the rest of the app is
    /// in the [`Applied`] it returns.
    pub(in crate::app) fn apply(
        &mut self,
        cmd: Command,
        env: &Env<'_>,
        origin: Origin,
    ) -> Result<Applied, CommandError> {
        let cmd = self.coerce(cmd)?;
        // Opening or closing a section is saved with the node and is no edit to take back, so
        // it leaves the history, and whatever a redo would put back, as they are.
        let fold = self.folds(&cmd);
        let continues = !fold && self.continues(&cmd, origin);
        // Taken before the mutation and kept only if it succeeds, so a refused command
        // leaves no undo step behind. A pointer, not a copy: the edit below writes through
        // `graph_mut`, which copies what it writes and leaves this graph as it was.
        let before = (!continues && !fold).then(|| (std::sync::Arc::clone(&self.graph), self.edit));
        let mut out = Applied::new(cmd.clone());

        match cmd {
            Command::AddNode {
                slug,
                at,
                workspace,
            } => {
                self.canvas(workspace)?;
                let id = add_node(self.graph_mut(), slug, at, workspace, env)
                    .ok_or(CommandError::NoSuchNodeKind(slug))?;
                self.mark(&mut out, id);
            }
            Command::AddPlaying {
                slug,
                at,
                workspace,
                ref file,
            } => {
                self.canvas(workspace)?;
                let id = add_node(self.graph_mut(), slug, at, workspace, env)
                    .ok_or(CommandError::NoSuchNodeKind(slug))?;
                if let Some(node) = self.graph_mut().get_mut(id) {
                    for option in node.def.options.iter().filter(|o| o.is_asset()) {
                        node.options.insert(option.key, file.clone());
                    }
                }
                self.mark(&mut out, id);
            }
            Command::Connect { from, to } => {
                // A cable that is already there is not an edit: nothing to log, publish or
                // rebuild.
                if !self
                    .graph_mut()
                    .connect(from, to)
                    .map_err(CommandError::Refused)?
                {
                    return Err(CommandError::AlreadyConnected { from, to });
                }
                self.mark(&mut out, to.node);
            }
            Command::Bridge {
                from,
                to,
                slug,
                inputs,
                output,
                options,
                at,
                workspace,
            } => {
                self.canvas(workspace)?;
                // Built on a copy — pointer bumps — and put on screen only once every cable
                // has landed. The menu offers only what `nodes::can_bridge` allows, and a
                // refusal there is a refusal of the whole gesture: the copy is dropped with
                // the node and whatever cables did land, so a command that failed leaves
                // nothing behind, not even the id the node would have spent.
                let mut graph = Graph::clone(&self.graph);
                let id = add_node(&mut graph, slug, at, workspace, env)
                    .ok_or(CommandError::NoSuchNodeKind(slug))?;
                // Set before the cables land, so the node is what the row said from its first
                // tick.
                let node = graph.get_mut(id).expect("just added");
                for &(key, value) in options {
                    if !crate::nodes::option_is_valid(node.def, key, value)
                        || !node.options.contains_key(key)
                    {
                        return Err(CommandError::NoSuchChoice(id, key));
                    }
                    node.options.insert(key, value.to_string());
                }
                inputs
                    .iter()
                    .try_for_each(|key| graph.connect(from, PortRef::new(id, key)).map(drop))
                    .and_then(|()| graph.connect(PortRef::new(id, output), to).map(drop))
                    .map_err(CommandError::Refused)?;
                self.graph = std::sync::Arc::new(graph);
                self.mark(&mut out, to.node);
            }
            Command::AddConnected {
                slug,
                at,
                workspace,
                end,
                key,
            } => {
                self.canvas(workspace)?;
                // On a copy, for the reason a bridge is: a refused cable leaves no node behind.
                let mut graph = Graph::clone(&self.graph);
                let id = add_node(&mut graph, slug, at, workspace, env)
                    .ok_or(CommandError::NoSuchNodeKind(slug))?;
                let made = PortRef::new(id, key);
                let downstream = if graph
                    .get(end.node)
                    .is_some_and(|n| n.output(end.key).is_some())
                {
                    graph.connect(end, made).map(|_| id)
                } else {
                    graph.connect(made, end).map(|_| end.node)
                };
                let downstream = downstream.map_err(CommandError::Refused)?;
                self.graph = std::sync::Arc::new(graph);
                self.mark(&mut out, downstream);
            }
            Command::Splice {
                node,
                from,
                to,
                input,
                output,
            } => {
                if self.graph.get(node).is_none() {
                    return Err(CommandError::NoSuchNode(node));
                }
                // On a copy: the old cable goes and the two new ones land, or nothing changes.
                let mut graph = Graph::clone(&self.graph);
                splice(&mut graph, node, (from, to), (input, output))?;
                self.graph = std::sync::Arc::new(graph);
                self.mark(&mut out, to.node);
            }
            Command::AddSpliced {
                slug,
                at,
                workspace,
                from,
                to,
                input,
                output,
            } => {
                self.canvas(workspace)?;
                // On a copy, for the reason a bridge is: a refused cable leaves no node behind.
                let mut graph = Graph::clone(&self.graph);
                let id = add_node(&mut graph, slug, at, workspace, env)
                    .ok_or(CommandError::NoSuchNodeKind(slug))?;
                splice(&mut graph, id, (from, to), (input, output))?;
                self.graph = std::sync::Arc::new(graph);
                self.mark(&mut out, to.node);
            }
            Command::Disconnect { to } => {
                if self.graph_mut().disconnect(to).is_empty() {
                    return Err(CommandError::NotConnected(to));
                }
                self.mark(&mut out, to.node);
            }
            Command::DisconnectEdge { from, to } => {
                if !self.graph_mut().disconnect_edge(from, to) {
                    return Err(CommandError::NotConnected(to));
                }
                self.mark(&mut out, to.node);
            }
            Command::DisconnectPort(port) => {
                let removed = self.graph_mut().disconnect_port(port);
                if removed.is_empty() {
                    return Err(CommandError::NotConnected(port));
                }
                // An output's edges each feed a different input, on a different node; an
                // input's is one. Marking every `to` covers both.
                for c in &removed {
                    self.mark(&mut out, c.to.node);
                }
            }
            Command::DisconnectAll(ref ids) => {
                if ids.is_empty() {
                    out.nothing = true;
                    return Ok(out);
                }
                for id in ids {
                    if self.graph.get(*id).is_none() {
                        return Err(CommandError::NoSuchNode(*id));
                    }
                }
                // Collected before the edges go: afterwards there is nothing left to walk.
                for id in ids {
                    self.mark(&mut out, *id);
                }
                for id in ids {
                    self.graph_mut().disconnect_node(*id);
                }
            }
            Command::ResetControls(ref ids) => {
                if ids.is_empty() {
                    out.nothing = true;
                    return Ok(out);
                }
                for id in ids {
                    if self.graph.get(*id).is_none() {
                        return Err(CommandError::NoSuchNode(*id));
                    }
                }
                for id in ids {
                    crate::nodes::reset_controls(self.graph_mut(), *id);
                    // The range is the node's own, so a reset of the node hands it back.
                    // Only the ranges: a note's text is not a control and a reset of the
                    // controls is not a reason to lose what somebody wrote.
                    self.graph_mut()
                        .get_mut(*id)
                        .expect("checked above")
                        .values
                        .retain(|_, v| v.range().is_none());
                }
                // Deliberately no recompile: every control is a uniform, and the options
                // this leaves alone are the only part of a node that changes generated code.
            }
            Command::MoveNodes { ref moves } => {
                // Checked before any is applied, so a move naming a stale node leaves the
                // rest of the selection where it was rather than half-moving it.
                for (node, _) in moves {
                    if self.graph.get(*node).is_none() {
                        return Err(CommandError::NoSuchNode(*node));
                    }
                }
                for (node, to) in moves {
                    self.graph_mut().get_mut(*node).expect("checked above").pos = *to;
                }
                // Position is not compile-relevant, so nothing is marked stale.
            }
            Command::SetAxes { node, key, axes } => {
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                // A key that is no input of this node, or two axes the same, would be a field
                // read along nothing the file could say.
                let Some(input) = n.def.input(key) else {
                    return Err(CommandError::NoSuchKey(node, key));
                };
                if !axes.is_valid() {
                    return Err(CommandError::NoSuchKey(node, key));
                }
                if n.axes_of(input.key) == axes {
                    out.nothing = true;
                    return Ok(out);
                }
                if axes == n.def.axes_start(input.key) {
                    n.axes.remove(input.key);
                } else {
                    n.axes.insert(input.key, axes);
                }
                // The read is the field's code, so every Output the node reaches rebuilds.
                self.mark(&mut out, node);
            }
            Command::SetNodeSize {
                node,
                width,
                height,
            } => {
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                // Anything that is not a size is no size at all: a NaN through undo would
                // be a node of no size, and a negative one a node drawn inside out.
                let size = |v: Option<f32>| v.filter(|v| v.is_finite() && *v > 0.0);
                n.dragged_width = size(width);
                n.dragged_height = size(height);
                // Nothing is marked stale: a body's size is layout, exactly as a position
                // is, and no shader has ever read one.
            }
            Command::SetControl { node, key, value } => {
                // Already checked and fitted by `coerce`.
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                n.controls.insert(key, value);
                recap(n, key);
                crate::nodes::timing::fit_offsets(n);
                // Deliberately no recompile: a parameter edit sets a uniform. That
                // asymmetry is what makes the instrument playable during a performance.
            }
            Command::SetControls { node, ref values } => {
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                for (key, value) in values {
                    n.controls.insert(key, *value);
                }
                for (key, _) in values {
                    recap(n, key);
                }
                crate::nodes::timing::fit_offsets(n);
            }
            Command::SetRange { node, key, range } => {
                // Already fitted to the definition's range by `coerce`.
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                n.values.insert(key, crate::graph::Value::Range(range));
                refit(n, key, range);
                // No recompile, for the same reason `SetControl` does not: a range moves a
                // uniform's ends, and the uniform is already a uniform.
            }
            Command::ClearRange { node, key } => {
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                // Both refusals before either write, so a command that fails leaves the
                // graph exactly as it found it: what `apply` publishes to the synth is the
                // result of a command, and a half-applied one would cross as a graph no
                // command produced. Only a range — a key holding a note's text is not a
                // range to clear.
                if n.values
                    .get(key)
                    .and_then(crate::graph::Value::range)
                    .is_none()
                {
                    return Err(CommandError::NoSuchKey(node, key));
                }
                let Some(range) = crate::nodes::default_range(n, key) else {
                    return Err(CommandError::NoSuchKey(node, key));
                };
                // This is what hands the range back: a guard that only looked would leave
                // the node's own range exactly where it was.
                n.values.remove(key);
                // An Offset goes round its period rather than to an end of it.
                crate::nodes::timing::fit_offsets(n);
                refit(n, key, range);
            }
            Command::SetValue {
                node,
                key,
                ref value,
            } => {
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                // A value the definition does not declare is not a value. The range half of
                // the map is `SetRange`'s business and arrives through its own command, so
                // this refuses one rather than writing a range nothing fitted.
                // A formula has `SetFormula`, since writing one can change the shader.
                // A timeline has `EditTimeline`, which holds it to what one may be.
                if value.range().is_some()
                    || value.formula().is_some()
                    || value.timeline().is_some()
                    || n.def.value(key).is_none_or(|v| {
                        v.dialect().is_some() || v.kind == crate::nodes::ValueKind::Timeline
                    })
                {
                    return Err(CommandError::NoSuchKey(node, key));
                }
                n.values.insert(key, value.clone());
                // Deliberately no recompile: a value reaches no generator and no uniform.
            }
            Command::EditTimeline { node, ref edit } => {
                let rate = |graph: &Graph| Some(graph.get(node)?.timeline()?.fps);
                let was = rate(&self.graph);
                let patches = |graph: &Graph| Some(graph.get(node)?.timeline()?.patches());
                let there = patches(&self.graph).unwrap_or_default();
                if !self.edit_timeline(node, &edit.changes)? {
                    out.nothing = true;
                    return Ok(out);
                }
                if let (Some(was), Some(now)) = (was, rate(&self.graph))
                    && was != now
                {
                    self.retime_automation(node, was, now);
                }
                // What is heard by itself is heard from the timeline once it is a clip, and not twice. A clip
                // of a Tape plays its file, so that one is let be.
                let new = patches(&self.graph).unwrap_or_default();
                for id in new.difference(&there) {
                    let node = self.graph_mut().get_mut(*id);
                    let speaks = |n: &&mut crate::graph::Node| {
                        n.def.option(soundout::SPEAKERS).is_some()
                            && n.def.slug != crate::nodes::sound::tape::DEF.slug
                    };
                    if let Some(node) = node.filter(speaks) {
                        let off = crate::nodes::OFF.to_owned();
                        node.options.insert(soundout::SPEAKERS, off);
                    }
                }
            }
            Command::Automate { to, timeline, at } => {
                let graph = Graph::clone(&self.graph);
                self.graph = std::sync::Arc::new(automated(graph, to, timeline, at, env)?);
                self.mark(&mut out, to.node);
            }
            Command::AutomateNew {
                to,
                ref name,
                layout,
            } => {
                let mut graph = Graph::clone(&self.graph);
                let on = graph.add_workspace(name.clone(), crate::graph::WorkspaceKind::Timeline);
                graph.set_layout(on, layout);
                let slug = crate::nodes::timeline::DEF.slug;
                let id = add_node(&mut graph, slug, Pos2::ZERO, on, env);
                let id = id.ok_or(CommandError::NoSuchNodeKind(slug))?;
                self.graph = std::sync::Arc::new(automated(graph, to, id, 0, env)?);
                // It has no use for a clip's rows until there is a clip.
                let rows = self.graph.get(id).and_then(|n| n.timeline());
                let rows = rows.into_iter().flat_map(|t| &t.rows);
                let mut changes = vec![Change::Looping(true)];
                changes.extend(rows.map(|row| Change::RemoveRow(row.id)));
                self.edit_timeline(id, &changes)?;
                self.mark(&mut out, id);
                self.mark(&mut out, to.node);
            }
            Command::AddActionRow { timeline, ref name } => {
                let mut graph = Graph::clone(&self.graph);
                let hits = Value::Hits(Hits::new(name.clone()));
                add_row(&mut graph, timeline, (&actionrow::DEF, hits), env)?;
                self.graph = std::sync::Arc::new(graph);
            }
            Command::AddNoteRows {
                timeline,
                ref rows,
                ref changes,
            } => {
                let was = std::sync::Arc::clone(&self.graph);
                let mut graph = Graph::clone(&self.graph);
                for notes in rows {
                    let notes = Value::Notes(notes.clone());
                    add_row(&mut graph, timeline, (&noterow::DEF, notes), env)?;
                }
                self.graph = std::sync::Arc::new(graph);
                if !changes.is_empty()
                    && let Err(e) = self.edit_timeline(timeline, changes)
                {
                    self.graph = was;
                    return Err(e);
                }
            }
            Command::Record {
                timeline,
                ref changes,
                ref notes,
            } => {
                let was = std::sync::Arc::clone(&self.graph);
                if !changes.is_empty()
                    && let Err(e) = self.edit_timeline(timeline, changes)
                {
                    self.graph = was;
                    return Err(e);
                }
                for (row, notes) in notes {
                    let held = self.graph_mut().get_mut(*row);
                    let Some(held) = held.filter(|n| n.notes().is_some()) else {
                        self.graph = was;
                        return Err(CommandError::NoSuchKey(*row, noterow::NOTES));
                    };
                    (held.values).insert(noterow::NOTES, Value::Notes(notes.clone()));
                }
            }
            Command::EditNotes { row, ref notes, .. } => {
                let held = self.graph.get(row).ok_or(CommandError::NoSuchNode(row))?;
                let was = held.notes();
                let was = was.ok_or(CommandError::NoSuchKey(row, noterow::NOTES))?;
                if was == notes {
                    out.nothing = true;
                    return Ok(out);
                }
                let node = self.graph_mut().get_mut(row).expect("just read");
                (node.values).insert(noterow::NOTES, Value::Notes(notes.clone()));
            }
            Command::NewSource {
                to,
                slug,
                ref name,
                layout,
            } => {
                let was = std::sync::Arc::clone(&self.graph);
                let made = self.on_new((slug, name.clone(), layout), env);
                let made = made.and_then(|id| {
                    let graph = self.graph_mut();
                    let key = graph.get(id).and_then(|n| n.def.outputs.first());
                    let from = PortRef::new(id, key.map_or("", |out| out.key));
                    graph.connect(from, to).map_err(CommandError::Refused)
                });
                if let Err(e) = made {
                    self.graph = was;
                    return Err(e);
                }
            }
            Command::RowInput {
                timeline,
                row,
                ref from,
            } => {
                let was = std::sync::Arc::clone(&self.graph);
                if let Err(e) = self.row_input(timeline, row, from, env) {
                    self.graph = was;
                    return Err(e);
                }
            }
            Command::Cover {
                timeline,
                row,
                at,
                ref name,
                layout,
                width,
            } => {
                let held = self.graph.get(timeline).and_then(|n| n.timeline());
                let held = held.ok_or(CommandError::NoSuchNode(timeline))?;
                // At the size of the film, so what is in the box lies on what is round it.
                let env = &Env {
                    output_resolution: Some(held.frame),
                    ..*env
                };
                let mut graph = Graph::clone(&self.graph);
                let on = graph.add_workspace(name.clone(), crate::graph::WorkspaceKind::Video);
                graph.set_layout(on, layout);
                let slug = crate::nodes::output::DEF.slug;
                // Where a new workspace has its Output, with the place of a node and of what goes into
                // that left free before it.
                let corner = Pos2::new(at_the_right(width, packed(2)), VERTICAL_MARGIN);
                let output = add_node(&mut graph, slug, corner, on, env);
                let output = output.ok_or(CommandError::NoSuchNodeKind(slug))?;
                let over = covering(held, &Source::Output(output), row, at);
                let (changes, row) = over.ok_or_else(|| {
                    CommandError::Failed("there is nothing under it there".into())
                })?;
                self.graph = std::sync::Arc::new(graph);
                self.edit_timeline(timeline, &changes)?;
                let to = PortRef::new(output, "input");
                self.graph =
                    std::sync::Arc::new(self.tagged(timeline, &Of::Under(row), to, env)?);
                self.mark(&mut out, output);
            }
            Command::DuplicatePatch {
                timeline,
                clip,
                ref name,
            } => {
                self.duplicate_patch(&mut out, (timeline, clip), name.clone(), env)?;
            }
            Command::Tag {
                timeline,
                ref of,
                to,
            } => {
                self.graph = std::sync::Arc::new(self.tagged(timeline, of, to, env)?);
                self.mark(&mut out, to.node);
            }
            Command::SetFormula {
                node,
                key,
                ref text,
            } => {
                let held = self
                    .graph
                    .get(node)
                    .ok_or(CommandError::NoSuchNode(node))?
                    .values
                    .get(key)
                    .and_then(crate::graph::Value::formula)
                    .ok_or(CommandError::NoSuchKey(node, key))?;
                if held.text() == text {
                    out.nothing = true;
                    return Ok(out);
                }
                if self.graph_mut().write_formula(node, key, text) == Some(true) {
                    self.mark(&mut out, node);
                }
            }
            Command::SetOption {
                node,
                key,
                ref value,
            } => {
                // The value the option already holds is not an edit: nothing to log, publish,
                // replan or rebuild. Asked of the graph as it stands, before a write copies it.
                let held = self.graph.get(node).and_then(|n| n.options.get(key));
                if held == Some(value) {
                    out.nothing = true;
                    return Ok(out);
                }
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                if !n.options.contains_key(key) {
                    return Err(CommandError::NoSuchKey(node, key));
                }
                let def = n.def;
                n.options.insert(key, value.clone());
                // A period that shrank takes its Offset round it, in the same step.
                crate::nodes::timing::fit_offsets(n);
                // A time mode puts one row away, and the cable into it goes in the same step,
                // so the switch and the disconnect are one undo.
                if !self.graph_mut().drop_inactive(node).is_empty() {
                    self.mark(&mut out, node);
                }
                // Only a `Code` option is in the shader. A `Uniform` one is an `int` the
                // program already reads and an `Asset` names a texture the renderer binds,
                // so neither is a reason to rebuild — which is what lets a crossfade method
                // change during a set and a clip be swapped without a stutter. Resolution
                // only reallocates, but paying one rebuild is cheaper than tracking which of
                // the `Code` options is which.
                if def
                    .option(key)
                    .is_none_or(crate::nodes::OptionDef::rebuilds)
                {
                    self.mark(&mut out, node);
                }
            }
            // An asset is never in the shader, so nothing is rebuilt.
            Command::ReplaceAsset { ref from, ref to } => {
                if from == to || !crate::project::library::repoint(self.graph_mut(), from, to) {
                    out.nothing = true;
                    return Ok(out);
                }
            }
            Command::SetSettings {
                node,
                ref options,
                ref controls,
            } => {
                // Every key already checked and fitted by `coerce`, so this cannot stop halfway.
                let n = self
                    .graph_mut()
                    .get_mut(node)
                    .ok_or(CommandError::NoSuchNode(node))?;
                let def = n.def;
                for (key, value) in options {
                    n.options.insert(key, value.clone());
                }
                for (key, value) in controls {
                    n.controls.insert(key, *value);
                }
                for (key, _) in controls {
                    recap(n, key);
                }
                crate::nodes::timing::fit_offsets(n);
                // And its time mode's: the cable into a row put away goes with it.
                if !self.graph_mut().drop_inactive(node).is_empty() {
                    self.mark(&mut out, node);
                }
                // The rule `SetOption` keeps: only a `Code` option is in the shader.
                if options.iter().any(|(key, _)| {
                    def.option(key)
                        .is_none_or(crate::nodes::OptionDef::rebuilds)
                }) {
                    self.mark(&mut out, node);
                }
            }
            Command::SetCollapsed {
                ref nodes,
                collapsed,
            } => {
                // Presentation only: nothing is marked stale. The ports and the cables are
                // untouched, so the shader that was running still describes the graph.
                for node in nodes {
                    if self.graph.get(*node).is_none() {
                        return Err(CommandError::NoSuchNode(*node));
                    }
                }
                for node in nodes {
                    self.graph_mut()
                        .get_mut(*node)
                        .expect("checked above")
                        .collapsed = collapsed;
                }
            }
            Command::SetLayout { workspace, mode } => {
                if !self.graph_mut().set_layout(workspace, mode) {
                    return Err(CommandError::NoSuchWorkspace(workspace));
                }
            }
            Command::ImportWorkspace { ref file } => {
                let (id, report, coming) = env
                    .project
                    .import_workspace_ahead(file, self.graph_mut())
                    .map_err(|e| CommandError::Failed(e.to_string()))?;
                self.arrived(&mut out, (id, report), &file.display().to_string());
                if let Some(arrived) = &mut out.imported {
                    arrived.coming = coming;
                }
            }
            Command::AddExample { index, height } => {
                let example = crate::examples::EXAMPLES
                    .get(index)
                    .ok_or_else(|| CommandError::Failed(format!("no example {index}")))?;
                self.add_example(&mut out, example, height, env)?;
            }
            Command::AutoArrange { workspace, height } => {
                self.canvas(workspace)?;
                self.arrange(workspace, height);
            }
            Command::Duplicate { ref nodes, offset } => {
                // Copy the node, not its definition's defaults: a duplicate that lost the
                // values someone had dialed in would be a new node with extra steps.
                let clip = self.lift(nodes)?;
                // No workspace named: a duplicate belongs where its original is, on all of
                // the workspaces the original is on.
                self.plant(&mut out, &clip, offset, None);
            }
            Command::Paste {
                ref clip,
                at,
                workspace,
            } => {
                self.canvas(workspace)?;
                let anchor = clip.anchor().ok_or(CommandError::EmptyClip)?;
                // Its media first: a clip names its files by where they are, and a file from
                // another project is copied into this one's `assets/` as an import copies it.
                let (brought, media) = bring_media(clip, env.project).unzip();
                // The anchor lands on `at` and the rest keeps its shape around it, so a
                // patch of six nodes arrives as the patch it was rather than as a pile.
                self.plant(
                    &mut out,
                    brought.as_ref().unwrap_or(clip),
                    at - anchor,
                    Some(workspace),
                );
                out.brought = media;
            }
            Command::DuplicateWorkspace { id, ref name } => {
                self.duplicate_workspace(&mut out, id, name.clone())?;
            }
            Command::AddWorkspace {
                ref name,
                kind,
                layout,
                seed,
            } => {
                let id = self.graph_mut().add_workspace(name.clone(), kind);
                self.graph_mut().set_layout(id, layout);
                // A workspace is a view: no node moved, so no shader changed — unless it was
                // born holding something, and then the Output it was born holding has one.
                match seed {
                    Seed::Empty => {}
                    Seed::Starter { width, transport } => {
                        let starter = crate::nodes::library::starter(kind);
                        self.seed_workspace(&mut out, id, starter, width, env);
                        let timeline = self.graph.timeline_on(id).map(|(timeline, _)| timeline);
                        if let (Some(node), Some(timeline)) = (transport, timeline) {
                            cue(self.graph_mut(), node, timeline);
                        }
                    }
                }
            }
            Command::RemoveWorkspace(id) => {
                if !self.graph.has_workspace(id) {
                    return Err(CommandError::NoSuchWorkspace(id));
                }
                if self.graph.workspaces().len() < 2 {
                    return Err(CommandError::LastWorkspace);
                }
                // Collected before the removal: afterwards the orphans and their edges are
                // gone, and the Outputs that fed from them cannot be found.
                let doomed = self.graph.nodes_only_on(id);
                for node in &doomed {
                    self.mark(&mut out, *node);
                }
                self.graph_mut()
                    .remove_workspace(id)
                    .expect("checked above");
                out.stale.retain(|o| !doomed.contains(o));
                out.removed = doomed;
                // A workspace that is gone has no tab. Session state, so the caller closes it
                // rather than it being part of the step this pushes.
                out.closed = Some(id);
            }
            Command::RenameWorkspace { id, ref name } => {
                if !self.graph_mut().rename_workspace(id, name.clone()) {
                    return Err(CommandError::NoSuchWorkspace(id));
                }
            }
            Command::SetBlurb { id, ref blurb } => {
                if !self.graph_mut().set_blurb(id, blurb.clone()) {
                    return Err(CommandError::NoSuchWorkspace(id));
                }
            }
            Command::MoveWorkspace { id, to } => {
                if !self.graph_mut().move_workspace(id, to) {
                    return Err(CommandError::NoSuchWorkspace(id));
                }
            }
            Command::ShowOn {
                ref nodes,
                workspace,
            } => {
                self.check_membership(nodes, workspace)?;
                for node in nodes {
                    self.graph_mut()
                        .get_mut(*node)
                        .expect("checked above")
                        .workspaces
                        .insert(workspace);
                }
            }
            Command::HideFrom {
                ref nodes,
                workspace,
            } => {
                // Every id checked before any is written, so a hide that would strand one
                // node leaves the whole selection where it was.
                self.check_membership(nodes, workspace)?;
                for node in nodes {
                    let on = &self.graph.get(*node).expect("checked above").workspaces;
                    if on.len() == 1 && on.contains(&workspace) {
                        return Err(CommandError::NoWorkspaceLeft(*node));
                    }
                }
                for node in nodes {
                    self.graph_mut()
                        .get_mut(*node)
                        .expect("checked above")
                        .workspaces
                        .remove(&workspace);
                }
            }
            Command::MoveTo {
                ref nodes,
                workspace,
            } => {
                self.check_membership(nodes, workspace)?;
                for node in nodes {
                    self.graph_mut()
                        .get_mut(*node)
                        .expect("checked above")
                        .workspaces = std::collections::BTreeSet::from([workspace]);
                }
            }
            Command::RemoveNodes(ref ids) => {
                // Each named once, by `coerce`, so a second removal of one cannot fail.
                for id in ids {
                    if self.graph.get(*id).is_none() {
                        return Err(CommandError::NoSuchNode(*id));
                    }
                }
                for id in ids {
                    // Collect before removing: afterwards the edges are gone.
                    self.mark(&mut out, *id);
                    self.graph_mut().remove_node(*id).expect("checked above");
                }
                out.stale.retain(|o| !ids.contains(o));
                out.removed.clone_from(ids);
            }
        }
        if cmd.reshapes() || matches!(cmd, Command::EditTimeline { .. }) {
            self.settle_tags(&mut out);
        }
        if cmd.reshapes() {
            // A formula waiting for its cables may have been given them.
            for node in self.graph_mut().settle_formulas() {
                self.mark(&mut out, node);
            }
            self.shape += 1;
        }
        // A new edit becomes an undo step, and anything undone is no longer reachable.
        if let Some((graph, serial)) = before {
            let step = Step::new(graph, &self.graph, cmd.clone(), serial);
            self.push_undo(step);
        } else if continues {
            self.continue_step(cmd.clone());
        }
        // A serial per state, taken whether or not the command opened a step: a gesture that
        // coalesces still changes the graph, and the title says so.
        self.next_edit += 1;
        self.edit = self.next_edit;
        if !fold {
            self.gesture_after(cmd, origin);
        }
        Ok(out)
    }

    /// Take nodes out of the graph whole, with the cables between them.
    ///
    /// The one place a clip is made. A duplicate lifts and plants in the same breath; a copy
    /// keeps what it lifted on the clipboard until a paste asks for it.
    pub(in crate::app) fn lift(&self, ids: &[NodeId]) -> Result<Clip, CommandError> {
        let mut nodes = Vec::with_capacity(ids.len());
        for id in ids {
            let node = self.graph.get(*id).ok_or(CommandError::NoSuchNode(*id))?;
            nodes.push(node.clone());
        }
        // Only edges with both ends inside the set. One from outside has no second source to
        // copy, and silently sharing the original's would make the copy a fan-out rather
        // than a copy.
        let index = |id: NodeId| ids.iter().position(|other| *other == id);
        let edges = self
            .graph
            .connections()
            .iter()
            .filter_map(|c| {
                Some(ClipEdge {
                    from: (index(c.from.node)?, c.from.key),
                    to: (index(c.to.node)?, c.to.key),
                })
            })
            .collect();
        Ok(Clip {
            nodes,
            edges,
            from: None,
        })
    }

    /// Put a clip's nodes in the graph under fresh ids, and its cables between them.
    ///
    /// `offset` moves the whole clip and `workspace` replaces every node's own set, which is
    /// what a paste names and a duplicate leaves alone.
    ///
    /// A bulk change, like a file: the effective types are worked out once, after the last
    /// cable, rather than after every node and cable.
    fn plant(
        &mut self,
        out: &mut Applied,
        clip: &Clip,
        offset: emath::Vec2,
        workspace: Option<WorkspaceId>,
    ) {
        let mut made = Vec::with_capacity(clip.nodes.len());
        self.graph_mut().begin_bulk();
        for node in &clip.nodes {
            let workspaces = workspace.map_or_else(
                || node.workspaces.clone(),
                |id| std::iter::once(id).collect(),
            );
            let new = self.graph.free_node_id();
            let copy = crate::graph::Node {
                pos: node.pos + offset,
                workspaces,
                ..node.clone()
            };
            self.graph_mut().insert_node(new, copy);
            made.push(new);
        }
        for edge in &clip.edges {
            let (Some(from), Some(to)) = (made.get(edge.from.0), made.get(edge.to.0)) else {
                continue;
            };
            // The set was a legal graph and the copy has the same shape, so this cannot
            // fail; if it ever does, the copy is still usable.
            let _ = self.graph_mut().connect_loading(
                PortRef::new(*from, edge.from.1),
                PortRef::new(*to, edge.to.1),
            );
        }
        // The copy's types from the copy's own cables and knobs, not the original's; a cable
        // that leaves reading a field as a number goes, as a refused one would have.
        self.graph_mut().settle_effective_types();
        // A copy of an Output with a name of its own goes out under a name of its own too.
        crate::nodes::output::settle_names(self.graph_mut(), &made);
        for id in &made {
            self.mark(out, *id);
        }
        out.planted = made;
    }

    /// Copy workspace `id` whole under `name`, beside it in project order, and with a timeline the
    /// patches its clips show that read it ([`Graph::patches_reading`]), each beside its own.
    ///
    /// Every node on them is copied as a plain node on the copies and nowhere else, shared or
    /// not, as an export writes it: a duplicate is a variation to change without changing the
    /// original, and a node still shared with it would be the original. The cables between
    /// them come with them, as a paste's do. **A cable arriving from a node on no copy comes
    /// too**, a second cable out of the same output, so the copy reads the clock or the source
    /// the original reads; **one leaving for a node elsewhere does not**, because that input
    /// already has the original's and taking it would change the original's patch.
    ///
    /// Answers the copy of each node.
    fn duplicate_workspace(
        &mut self,
        out: &mut Applied,
        id: WorkspaceId,
        name: String,
    ) -> Result<HashMap<NodeId, NodeId>, CommandError> {
        if self.graph.workspace(id).is_none() {
            return Err(CommandError::NoSuchWorkspace(id));
        }
        let mut from = self.graph.patches_reading(id);
        let mut copies = HashMap::from([(id, self.add_copy(id, name))]);
        for patch in &from {
            let workspaces = self.graph.workspaces().iter();
            let taken = workspaces.map(|w| w.name.as_str()).collect();
            let name = self.graph.workspace(*patch).map(|w| w.name.as_str());
            let name = crate::app::tabs::copy_name(name.unwrap_or_default(), &taken);
            copies.insert(*patch, self.add_copy(*patch, name));
        }
        from.insert(id);
        let nodes = self.graph.iter();
        let nodes = nodes.filter(|(_, n)| !n.workspaces.is_disjoint(&from));
        let ids: Vec<NodeId> = nodes.map(|(id, _)| id).collect();
        let mut clip = self.lift(&ids)?;
        for node in &mut clip.nodes {
            let on = node.workspaces.iter();
            node.workspaces = on.filter_map(|w| copies.get(w).copied()).collect();
        }
        // Where the original's nodes are, on a canvas of its own.
        self.plant(out, &clip, emath::Vec2::ZERO, None);
        let now: HashMap<NodeId, NodeId> = ids.into_iter().zip(out.planted.clone()).collect();
        for copy in now.values() {
            let node = self.graph.get(*copy);
            if node.is_some_and(|n| n.timeline().is_some() || n.cue().is_some()) {
                self.graph_mut().repatch(*copy, &now);
            }
        }
        let cables = self.graph.connections().iter();
        let inbound: Vec<(PortRef, PortRef)> = cables
            .filter(|c| !now.contains_key(&c.from.node))
            .filter_map(|c| Some((c.from, PortRef::new(*now.get(&c.to.node)?, c.to.key))))
            .collect();
        for (from, to) in inbound {
            // The original took this cable, and the copy has the original's shape, so a
            // refusal would mean the graph moved under it; the copy is usable without it.
            if let Err(e) = self.graph_mut().connect(from, to) {
                log::debug!("a duplicate could not take a cable from outside: {e}");
            }
        }
        Ok(now)
    }

    /// Have a clip of a patch play a copy of its own ([`Command::DuplicatePatch`]).
    ///
    /// **The copy has the layers under the row that its clip is on**, where the original has those under
    /// another: a clip that was moved or copied to a row is then of what is under it there. With no row
    /// of pictures beneath, it has what the original has.
    fn duplicate_patch(
        &mut self,
        out: &mut Applied,
        (timeline, id): (NodeId, ClipId),
        name: String,
        env: &Env<'_>,
    ) -> Result<(), CommandError> {
        let held = self.graph.get(timeline).and_then(|n| n.timeline());
        let held = held.ok_or(CommandError::NoSuchNode(timeline))?;
        let no = || CommandError::Failed("that is no clip of a patch that can change".into());
        let found = held.find(id).filter(|_| !held.is_locked(id));
        let (row, clip) = found.ok_or_else(no)?;
        let patch = clip.source.patch().ok_or_else(no)?;
        let on = self.graph.patch_of(patch).ok_or_else(no)?;
        let under = Of::Under(row.id);
        let covers = under.has_pictures(held);
        let (row, mut clip) = (row.id, clip.clone());

        let copies = self.duplicate_workspace(out, on, name)?;
        clip.source = clip.source.patched(*copies.get(&patch).ok_or_else(no)?);
        self.edit_timeline(timeline, &[Change::Put { row, clip }])?;
        if covers {
            let tags = self.graph.tags_of(timeline);
            let others = tags.filter(|(_, of)| matches!(of, Of::Under(_)) && **of != under);
            let others: Vec<NodeId> = others.map(|(id, _)| id).collect();
            let copies: Vec<NodeId> = copies.into_values().collect();
            let cables = self.graph.connections().iter();
            let theirs =
                cables.filter(|c| others.contains(&c.from.node) && copies.contains(&c.to.node));
            for to in theirs.map(|c| c.to).collect::<Vec<_>>() {
                self.graph = std::sync::Arc::new(self.tagged(timeline, &under, to, env)?);
            }
        }
        Ok(())
    }

    /// An empty workspace of this one's kind, layout and blurb, straight after it.
    fn add_copy(&mut self, of: WorkspaceId, name: String) -> WorkspaceId {
        let graph = self.graph_mut();
        let at = graph.workspaces().iter().position(|w| w.id == of);
        let at = at.expect("the caller has it from the graph");
        let from = graph.workspaces()[at].clone();
        let copy = graph.add_workspace(name, from.kind);
        graph.set_layout(copy, from.layout);
        graph.set_blurb(copy, from.blurb);
        graph.move_workspace(copy, at + 1);
        copy
    }

    /// Every node exists and the workspace exists, checked before a membership command
    /// writes anything.
    fn check_membership(
        &self,
        nodes: &[NodeId],
        workspace: WorkspaceId,
    ) -> Result<(), CommandError> {
        self.canvas(workspace)?;
        for node in nodes {
            if self.graph.get(*node).is_none() {
                return Err(CommandError::NoSuchNode(*node));
            }
        }
        Ok(())
    }

    /// The workspace exists and is one a node can be put on: a timeline holds the node it is and
    /// its automation rows, and nothing is put there by hand.
    fn canvas(&self, workspace: WorkspaceId) -> Result<(), CommandError> {
        match self.graph.workspace(workspace) {
            None => Err(CommandError::NoSuchWorkspace(workspace)),
            Some(w) if !w.kind.is_canvas() => Err(CommandError::NoCanvas(workspace)),
            Some(_) => Ok(()),
        }
    }

    /// Fit a command's payload to the node definition before anything applies or logs it.
    ///
    /// A control's value is fitted to its declared type and its range, a range to the
    /// definition's, and an option's value is refused where the definition does not offer
    /// it; a removal names each node once. Doing it here rather than in the widget means the
    /// bus, a saved file and anything mapped to a controller all get the same treatment:
    /// nothing downstream re-checks the variant against the declared type, and nothing
    /// downstream clamps.
    fn coerce(&self, cmd: Command) -> Result<Command, CommandError> {
        match cmd {
            Command::SetControl { node, key, value } => {
                let n = self.graph.get(node).ok_or(CommandError::NoSuchNode(node))?;
                let def = n.def;
                let range = crate::nodes::control_range(def, n, key);
                let (key, value) = crate::nodes::coerce_control(def, key, value, range)
                    .ok_or(CommandError::NoSuchKey(node, key))?;
                Ok(Command::SetControl { node, key, value })
            }
            Command::SetControls { node, values } => {
                let n = self.graph.get(node).ok_or(CommandError::NoSuchNode(node))?;
                let def = n.def;
                // Every key fitted before any is written, so a handle naming one bad key
                // moves neither axis rather than half of one.
                let values = values
                    .into_iter()
                    .map(|(key, value)| {
                        let range = crate::nodes::control_range(def, n, key);
                        crate::nodes::coerce_control(def, key, value, range)
                            .ok_or(CommandError::NoSuchKey(node, key))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Command::SetControls { node, values })
            }
            Command::SetRange { node, key, range } => {
                let n = self.graph.get(node).ok_or(CommandError::NoSuchNode(node))?;
                let (key, range) = crate::nodes::coerce_range(n.def, key, range)
                    .ok_or(CommandError::NoSuchKey(node, key))?;
                Ok(Command::SetRange { node, key, range })
            }
            Command::SetOption { node, key, value } => {
                let n = self.graph.get(node).ok_or(CommandError::NoSuchNode(node))?;
                // The loader's rule, so the bus cannot store what a file would not open.
                if n.def.option(key).is_some() && !crate::nodes::option_is_valid(n.def, key, &value)
                {
                    return Err(CommandError::NoSuchChoice(node, key));
                }
                // An Output's send name is made its own here, so the step holds the name it
                // went out under rather than the one typed.
                let value = crate::nodes::fit_option(&self.graph, node, key, value);
                Ok(Command::SetOption { node, key, value })
            }
            Command::SetSettings {
                node,
                options,
                controls,
            } => {
                let n = self.graph.get(node).ok_or(CommandError::NoSuchNode(node))?;
                let def = n.def;
                // `SetOption`'s rules, key by key — except that a key the node does not
                // declare is refused rather than stored, since a button names only what its
                // own node has.
                let options = options
                    .into_iter()
                    .map(|(key, value)| {
                        let key = def
                            .option(key)
                            .ok_or(CommandError::NoSuchKey(node, key))?
                            .key;
                        if !crate::nodes::option_is_valid(def, key, &value) {
                            return Err(CommandError::NoSuchChoice(node, key));
                        }
                        Ok((key, crate::nodes::fit_option(&self.graph, node, key, value)))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let controls = controls
                    .into_iter()
                    .map(|(key, value)| {
                        let range = crate::nodes::control_range(def, n, key);
                        crate::nodes::coerce_control(def, key, value, range)
                            .ok_or(CommandError::NoSuchKey(node, key))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Command::SetSettings {
                    node,
                    options,
                    controls,
                })
            }
            Command::RemoveNodes(mut ids) => {
                let mut seen = std::collections::HashSet::with_capacity(ids.len());
                ids.retain(|id| seen.insert(*id));
                Ok(Command::RemoveNodes(ids))
            }
            other => Ok(other),
        }
    }

    /// Mark every Output whose shader depends on this node.
    ///
    /// Only structural change reaches here. A parameter edit sets a uniform and never
    /// recompiles, which is what makes the instrument playable.
    pub(super) fn mark(&self, out: &mut Applied, node: NodeId) {
        for output in self.graph.downstream_outputs(node) {
            if !out.stale.contains(&output) {
                out.stale.push(output);
            }
        }
    }

    /// What an import leaves for the rest of the app, wherever the file came `from`: its
    /// problems logged, every node it brought marked, and the report.
    fn arrived(
        &self,
        out: &mut Applied,
        (id, report): (WorkspaceId, crate::project::ImportReport),
        from: &str,
    ) {
        for w in &report.warnings {
            log::warn!("importing {from}: {w}");
        }
        for missing in &report.missing {
            log::warn!("import could not find {missing}");
        }
        // Every Output that arrived has no shader yet, and neither has anything downstream
        // of a node the import re-pointed.
        for workspace in report.patches.iter().chain([&id]) {
            for (node, _) in self.graph.on_workspace(*workspace) {
                self.mark(out, node);
            }
        }
        out.imported = Some(Arrived {
            workspace: id,
            said: report.to_string(),
            coming: Vec::new(),
        });
    }

    /// One of the Example Library's files, imported. Each canvas of it is a strip at the
    /// positions the arrange gives for `height`, whatever the file holds.
    fn add_example(
        &mut self,
        out: &mut Applied,
        example: &crate::examples::Example,
        height: f32,
        env: &Env<'_>,
    ) -> Result<(), CommandError> {
        let imported = env
            .project
            .import_workspace_text(example.file, example.title, None, self.graph_mut())
            .map_err(|e| CommandError::Failed(format!("import failed: {e}")))?;
        let mut arrived = imported.1.patches.clone();
        arrived.push(imported.0);
        let from = format!("the example {}/{}", example.category, example.title);
        self.arrived(out, imported, &from);
        for workspace in arrived {
            if self.canvas(workspace).is_ok() {
                self.graph_mut()
                    .set_layout(workspace, crate::graph::LayoutMode::Linear);
                self.arrange(workspace, height);
            }
        }
        Ok(())
    }

    /// Move every node on one workspace to where `ui::layout::arrange` puts it for a strip of
    /// `height`.
    fn arrange(&mut self, workspace: WorkspaceId, height: f32) {
        let placed = crate::ui::layout::arrange(&self.graph, workspace, height);
        for (id, pos) in placed {
            if let Some(node) = self.graph_mut().get_mut(id) {
                node.pos = pos;
            }
        }
    }

    /// Fill a brand-new workspace with its kind's starter patch, `nodes::library::starter`:
    /// the first node at the left, an Output at the right, anything between them centered in
    /// the gap, each cabled into the next.
    ///
    /// Inside the `AddWorkspace` command rather than beside it, so the whole tab — nodes,
    /// cables and all — is one undo step.
    ///
    /// The Output is placed against `width`, the canvas as it was when the tab was asked for.
    /// A window narrower than the nodes side by side falls back to a fixed step between each
    /// rather than stacking them on top of each other.
    pub(super) fn seed_workspace(
        &mut self,
        out: &mut Applied,
        workspace: WorkspaceId,
        starter: Starter,
        width: f32,
        env: &Env<'_>,
    ) -> Vec<NodeId> {
        use crate::ui::canvas;
        let mut placed: Vec<(NodeId, f32)> = Vec::new();
        for slug in starter.nodes {
            let Some(id) = add_node(self.graph_mut(), slug, Pos2::ZERO, workspace, env) else {
                return Vec::new();
            };
            let w = self
                .graph
                .get(id)
                .map_or(canvas::NODE_WIDTH, canvas::node_width);
            placed.push((id, w));
        }
        // A fixed step apart from the left, which is where everything stands on a narrow
        // canvas, overlapping where a node is wider than the step; the last pushed to the
        // right edge, and the middle centered between.
        let packed: Vec<f32> = (0..placed.len()).map(packed).collect();
        let mut xs = packed.clone();
        if let Some(last) = xs.len().checked_sub(1).filter(|l| *l > 0) {
            xs[last] = at_the_right(width, packed[last]);
            let (left, right) = (packed[0] + placed[0].1, xs[last]);
            let middle: f32 = placed[1..last].iter().map(|(_, w)| w).sum();
            let gap = (right - left - middle) / last as f32;
            let mut at = left;
            for i in 1..last {
                at += gap;
                xs[i] = at.max(packed[i]);
                at += placed[i].1;
            }
        }
        for ((id, _), x) in placed.iter().zip(xs) {
            if let Some(node) = self.graph_mut().get_mut(*id) {
                node.pos = Pos2::new(x, VERTICAL_MARGIN);
            }
        }
        // A refusal here would mean the definitions had drifted apart, which the registry
        // tests would have caught first; there is nothing useful to do about it at run time
        // beyond leaving those nodes uncabled.
        for (pair, (from, into)) in placed.windows(2).zip(starter.cables) {
            if let Err(e) = self.graph_mut().connect(
                crate::graph::PortRef::new(pair[0].0, from),
                crate::graph::PortRef::new(pair[1].0, into),
            ) {
                log::debug!("a new workspace could not be cabled up: {e}");
            }
        }
        for (id, _) in &placed {
            if self.graph.get(*id).is_some_and(|n| n.def.is_output) {
                self.mark(out, *id);
            }
        }
        placed.into_iter().map(|(id, _)| id).collect()
    }

    /// Change a timeline, and say whether that left it other than it was.
    pub(super) fn edit_timeline(
        &mut self,
        node: NodeId,
        changes: &[Change],
    ) -> Result<bool, CommandError> {
        let held = self.graph.get(node).ok_or(CommandError::NoSuchNode(node))?;
        let mut values = held.def.values.iter();
        let key = values.find(|v| v.kind == ValueKind::Timeline);
        let (Some(key), Some(timeline)) = (key, held.timeline()) else {
            return Err(CommandError::NoSuchKey(node, crate::nodes::timeline::CLIPS));
        };
        let mut now = timeline.apply(changes).map_err(CommandError::Timeline)?;
        self.join_tags(node, &now);
        now.forget_makings();
        let held = self.graph.get(node).and_then(|n| n.timeline());
        if held.is_some_and(|held| **held == now) {
            return Ok(false);
        }
        let now = Value::Timeline(std::sync::Arc::new(now));
        let n = self.graph_mut().get_mut(node).expect("just read");
        n.values.insert(key.key, now);
        Ok(true)
    }

    /// Every key of a timeline's automation rows at the moment it was at, with that at another rate.
    fn retime_automation(&mut self, timeline: NodeId, from: Fps, to: Fps) {
        let rows = self.graph.automation_of(timeline);
        let rows: Vec<(NodeId, Automation)> = rows.map(|(id, row)| (id, row.clone())).collect();
        for (id, mut row) in rows {
            row.retime(from, to);
            let node = self.graph_mut().get_mut(id).expect("just read");
            (node.values).insert(automationrow::KEYS, Value::Automation(row));
        }
    }
}

/// Where the `nth` node of a new workspace's patch is from the left, a fixed step apart.
fn packed(nth: usize) -> f32 {
    let step = crate::ui::canvas::NODE_WIDTH + HORIZONTAL_MARGIN;
    (nth as f32).mul_add(step, HORIZONTAL_MARGIN)
}

/// Where an Output is at the right of a canvas this wide, and no further left than `least`.
fn at_the_right(width: f32, least: f32) -> f32 {
    (width - crate::ui::canvas::OUTPUT_NODE_WIDTH - HORIZONTAL_MARGIN).max(least)
}

/// The graph with a row on this timeline for one of a node's numbers, or of its buttons.
fn automated(
    mut graph: Graph,
    to: PortRef,
    timeline: NodeId,
    at: Frames,
    env: &Env<'_>,
) -> Result<Graph, CommandError> {
    let no = || CommandError::NoSuchKey(to.node, to.key);
    let node = graph.get(to.node);
    let node = node.ok_or(CommandError::NoSuchNode(to.node))?;
    let input = node.def.input(to.key).ok_or_else(no)?;
    let name = input.label.to_owned();
    let row = if input.ty.is_event() {
        (&actionrow::DEF, Value::Hits(Hits::new(name)))
    } else {
        let range = crate::nodes::control_range(node.def, node, to.key).ok_or_else(no)?;
        let key = Key {
            at,
            value: node.number(to.key),
            ease: Ease::default(),
        };
        let row = Automation {
            name,
            range,
            log: matches!(input.control, Control::Number { log: true, .. }),
            keys: Curve::new(key),
        };
        (&automationrow::DEF, Value::Automation(row))
    };
    let from = add_row(&mut graph, timeline, row, env)?;
    graph.connect(from, to).map_err(CommandError::Refused)?;
    Ok(graph)
}

/// Put a row that is a node of this kind on a timeline, holding this, and say what its cables are
/// from.
fn add_row(
    graph: &mut Graph,
    timeline: NodeId,
    (def, held): (&'static crate::nodes::NodeDef, Value),
    env: &Env<'_>,
) -> Result<PortRef, CommandError> {
    let on = graph.get(timeline).filter(|n| n.timeline().is_some());
    let on = on.and_then(|n| n.workspaces.first().copied());
    let on = on.ok_or(CommandError::NoSuchNode(timeline))?;
    let no = CommandError::NoSuchNodeKind(def.slug);
    let (Some(value), Some(out)) = (def.values.first(), def.outputs.first()) else {
        return Err(no);
    };
    let id = add_node(graph, def.slug, Pos2::ZERO, on, env).ok_or(no)?;
    let node = graph.get_mut(id).expect("just added");
    node.values.insert(value.key, held);
    Ok(PortRef::new(id, out.key))
}

/// Move the range of every control that follows the one just written, and refit its value.
///
/// Inside `SetControl` rather than beside it, so a kaleidoscope's Segments and the Source
/// Segment range it caps are one undo step and one published graph. Which controls follow
/// which is `crate::nodes::capped_ranges`, so nothing here knows what node it is editing.
fn recap(node: &mut crate::graph::Node, changed: &'static str) {
    for (key, range) in crate::nodes::capped_ranges(node.def, node, changed) {
        node.values.insert(key, crate::graph::Value::Range(range));
        refit(node, key, range);
    }
}

/// Pull a control's stored value back inside a range that just moved.
///
/// Without this a narrowed range leaves the value outside its own track, and the fill
/// behind the number would be pinned to an end that no longer means what it shows.
fn refit(node: &mut crate::graph::Node, key: &'static str, range: crate::graph::ControlRange) {
    if let Some(ControlValue::Float(v)) = node.controls.get(key) {
        let fitted = v.clamp(range.min, range.max);
        node.controls.insert(key, ControlValue::Float(fitted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::graph::{LayoutMode, WorkspaceKind};
    use crate::timeline::edit::{Edit, placing};
    use crate::timeline::{Shape, Source};

    /// **An example that is a timeline is added as it is**, after its patches, and each of those
    /// is a strip arranged as any example is.
    #[test]
    fn a_timeline_is_added_as_it_is_with_its_patches_on_strips() {
        let mut app = App::headless();
        let workspace = app.graph().default_workspace();
        for slug in ["output", "checkerboard"] {
            let at = Pos2::ZERO;
            let add = Command::AddNode {
                slug,
                at,
                workspace,
            };
            app.apply(add).unwrap();
        }
        let patch = app.graph().shown_output(workspace).unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (node, timeline) = app.graph().timeline_on(on).unwrap();
        let media = [(Source::Output(patch), Shape::default())];
        let edit = Edit::new("Add clips", placing(timeline, &media, 0, 0).0);
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        let graph = app.graph();
        let on_it = graph.workspace(on).unwrap();
        let file = crate::workspace::WorkspaceFile::leaving(graph, on_it);
        let example = crate::examples::Example {
            category: "Timelines",
            title: "One patch",
            file: crate::workspace::to_text(&file).unwrap().leak(),
        };

        let mut doc = Document::default();
        let env = Env {
            project: app.project(),
            output_resolution: app.preferences().output_resolution,
        };
        let mut out = Applied::new(Command::AddExample {
            index: 0,
            height: 700.0,
        });
        doc.add_example(&mut out, &example, 700.0, &env).unwrap();
        let arrived = out.imported.expect("it arrived");
        let patches = doc.graph().played_by(arrived.workspace);
        assert_eq!(patches.len(), 1);
        let strip = *patches.first().unwrap();
        assert_eq!(doc.graph().layout_of(strip), LayoutMode::Linear);
        let layout = |id| doc.graph().layout_of(id);
        assert_eq!(layout(arrived.workspace), app.graph().layout_of(on));
        let placed = crate::ui::layout::arrange(doc.graph(), strip, 700.0);
        for (id, at) in &placed {
            assert_eq!(doc.graph().get(*id).unwrap().pos, *at);
        }
        assert_eq!(placed.len(), 2);
        let here = doc.graph().timeline_on(arrived.workspace).unwrap().1;
        let there = app.graph().timeline_on(on).unwrap().1;
        assert_eq!(here.clips().count(), there.clips().count());
        assert_eq!(out.stale.len(), 2, "the patch, and the timeline itself");
    }
}
